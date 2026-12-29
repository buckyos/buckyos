# klog 50 万种子 / 1 小时长跑结果核查

## 提交与核查范围

上一轮独立参考模型、业务历史验证及快照安装竞态修复已提交到 `feature/klog`：`2f88ca3e3`（Add independent history validation and stabilize snapshot installation）。没有推送或创建 PR。

本轮只分析已保存报告/日志，并只读核对专用 VM 104–106 和 PVE：身份、内存统计、内核 OOM、服务退出、定时器恢复及 PVE 指标实现。没有重启 VM/daemon、调整内存或 balloon、清缓存、重跑负载、删除失败数据或修改生产源码。本记录是提交后的新增分析记录，未随上述提交纳入。

## 本轮没有达到长跑验收要求

原报告：`src/target/klog-validation/vm-3277223529ea/result.json`。run ID 为 `993dea3261fe4206ae2e985159baa3e4`，客体现场保留在 `/var/lib/klog-lab/runs/run-993dea3261fe4206ae2e985159baa3e4`。

参数为 500000 条初始日志、持续阶段 3600 秒、持续阶段速率上限 10/s。执行约 4237 秒后失败，错误为 `append retry deadline expired with an unconfirmed outcome`。失败发生在 `offline_write` 造数阶段；尚未恢复隔离 Follower、执行大状态快照追赶及全量核对，也没有进入 `run_soak`。没有 `soak.json` 或 soak 窗口日志符合这个阶段判定。

指定的 1 小时从初始造数、追赶和完整核对结束后才计时；总墙钟运行超过 1 小时不代表完成了 1 小时持续负载。

从已保存的真实请求日志重新统计：

- 411476 个日志请求 intent，411472 个已确认请求和 411472 个不同确认 ID；已确认 sequence 覆盖 1～411472。
- baseline 的 1000 个 meta 写有确认。
- 累计 601 次未确认尝试，全为 RPC HTTP 408 / Timeout；前面的重试多数后来得到确认。
- 最后 sequence 411473～411476 四个请求未在确认期限内获得结果。它们可能已提交或稍后提交，不能解释为确定丢失，也不能当作成功。
- 最终副本全量核对没有运行；报告 `acknowledged_entries_verified=0` 表示这一验证未完成，并非没有成功写入。现有 ACK journal 的唯一性检查不替代最终存储内容核对。

本轮 VM 使用已留证的旧二进制 `5852fddf3af011c5eba894b9e5814040181be135073899bf6c973ab9a5377901`，不含刚提交的安装竞态修复。启动报告记录的 HEAD 是 d96800f39 且工作树有未提交变化，不能把它当成纯 d96800f39 构建。已比对报告的源码摘要：state_store/store.rs、state_store/rocksdb.rs、state_machine/machine.rs、large_state.rs、soak.rs 均与当前源码一致，以下构建阻塞分析适用于这次运行。

## 内存没有耗尽证据

测试期 100 ms 资源采样结果如下；每台约 4.2 万个样本，最大采样间隔约 1.94～1.97 秒，不能保证捕获所有瞬时峰值。

| VM | 角色 | daemon RSS 采样峰值 | 客体 MemAvailable 最低 | 数据卷最低可用 | 快照临时逻辑字节峰值 |
| --- | --- | ---: | ---: | ---: | ---: |
| 104 | Leader | 407.5 MiB | 1154.2 MiB | 23.41 GiB | 984.3 MiB |
| 105 | 被隔离的 Follower | 46.2 MiB | 1553.7 MiB | 26.82 GiB | 0 |
| 106 | 多数派 Follower | 300.0 MiB | 1235.5 MiB | 24.31 GiB | 995.4 MiB |

均未触发已有 RSS >1536 MiB、MemAvailable <256 MiB 或磁盘可用 <1 GiB 的停止阈值。资源报告完整结束。此处临时字节是采样的磁盘逻辑使用，不是内存，也不冒充 reservation 峰值；本轮尚未产生完整追赶资源验收。

只读检查确认三个 boot ID 与测试期一致，`/proc/vmstat` 的 `oom_kill` 均为 0；测试覆盖时段内核日志没有 OOM、I/O error、hung task 等匹配记录，daemon 日志没有 Fatal/存储错误退出，末尾是清理触发的 SIGTERM。当前服务均 inactive、没有 active-run owner，APT 两个 timer 已恢复 active。

### 为什么 PVE 显示接近 2 GiB

现场 PVE 配置为 memory=2048、balloon=0，status/current 没有 ballooninfo。读取当前宿主 `/usr/share/perl5/PVE/QemuServer.pm`：2593～2599 行附近默认将 `mem` 设为 VM cgroup 的 `memhost`；只有取得 balloon 的 total/free 数据才覆盖为客体口径。因此本轮图表主要显示宿主为整个 VM 承担的内存，包括 QEMU/客体页，不是 klog RSS。已经被客体使用后成为缓存或空闲的页，也不能由这个宿主指标区分。

PVE 曲线接近 2 GiB 是真实的宿主口径观测；它与客体还有 1 GiB 以上可用内存可以同时成立。核查时三台客体 MemAvailable 约 1.51/1.57/1.54 GiB，Cached 约 0.58/1.37/0.95 GiB；这些是停止负载后的当前值，不能倒推运行期每个时刻的缓存构成。Linux 的 MemAvailable 会考虑可回收文件缓存和部分 slab，适合与进程 RSS、OOM 一起判断客体余量。[Linux 内核说明](https://docs.kernel.org/filesystems/proc.html#meminfo)

现有证据不支持将这次失败归因于 VM 内存上限，也不足以认证 2 GiB 已能承受完整 50 万快照追赶和 1 小时长跑：后续高压阶段没有执行。

## 失败路径：快照构建长期占用写锁

日志时间为 UTC；以下转换为北京时间 2026-12-30：

| 时间 | Leader 104 的证据 |
| --- | --- |
| 01:35:02 | `RocksDbGeneration build_snapshot dispatch: mode=BackupEngine`，node-1.daemon.log 第 846069 行 |
| 01:35:04～01:35:31 | 同批业务请求连续收到 3 秒 RPC middleware 超时；四个请求各自重试，最终超过 30 秒确认上限 |
| 01:35:34.483 | 快照 ID `1798565734483072309_T1-N1_185274_84_425010` 的生成时间；生成发生在 build_state_snapshot 返回之后 |
| 01:35:45 | `Built consistent state snapshot`，第 846149 行，随后 purge/reuse；从 dispatch 到发布约 43 秒 |
| 01:35:46 起 | 测试清理发送 SIGTERM，随后其他节点退出 |

`KLogStateStoreManager::build_state_snapshot`（store.rs:503）在 `run_locked` 内调用状态库 build；`run_locked`（store.rs:234 附近）把 mutation 锁带入 blocking 任务。`build_file_archive`（rocksdb.rs:1074）在同一调用里完成原生 BackupEngine 备份、归档复制/摘要和 fsync。`apply_entry` 也需要这个 mutation 锁。

快照 ID 在内层构建结束、外层保存之前生成。结合秒级 dispatch 日志，本次内层持锁阶段约 31.5～32.5 秒，已超过业务 30 秒确认上限；整个构建/外层发布约 43 秒。不是把全部 43 秒都算成 mutation 持锁。外层保存耗时约 11 秒；当前日志不能进一步精确拆分原生备份、摘要 CPU、磁盘读写和 fsync 的成本。

Follower 106 同时构建，最后一份 dispatch 到发布约 31 秒，内层约 21.4～22.4 秒。当前证据能定位业务被长时快照临界区阻塞；尚未用分阶段计时/系统 I/O 观测确定每项成本占比。

复用逻辑没有出现此前的重复按需重建现象：Leader 有 978 次 `Reusing current snapshot`、0 次 `Rebuilding current snapshot`；Leader 和多数派 Follower 各完成 85 份快照，与本轮每 5000 条 Raft 日志触发的策略相符。此次问题发生在正常策略构建越来越大的快照期间，与刚修复的候选 generation 安装/fsync 竞态属于不同路径。

## 后续优先级

1. 将一致状态和 metadata 的捕获与长时备份/归档分开：短锁冻结不可变原生视图，后续复制、摘要、fsync 使用有界后台任务；保持 generation 引用、临时预算、取消行为、安装原子性和 purge 屏障。
2. 加构建各阶段耗时、mutation 锁等待、业务逻辑请求总耗时（含重试）及 I/O 压力观测。回归应人为暂停归档，验证业务仍能推进，并验证归档对应正确 applied/membership/GC/retention 边界。
3. 本机回归通过后再做 50 万初始造数/追赶，最后单独执行完整 1 小时持续阶段，继续保存这轮失败。根据实际 guest 余量再决定是否扩内存；当前先解决已证实的构建阻塞。

本轮没有以扩大超时、减少验收项或修改测试结果来放行，也没有执行新的长任务。

## 证据位置

- 原始外层结果：`src/target/klog-validation/vm-3277223529ea/result.json`
- 原始资源汇总：同目录 `measurements.json`
- 原始请求与 daemon 日志：同目录 `validation/cases/vm-soak/large_state__sustained_load_and_full_history-fc94746d/state/buckyos_klog_daemon_it_1364239_1798561515353359022_0_cross-vm/`
- 本轮派生证据：`src/target/klog-validation/soak-review-20261230/summary.json`、`guest-*.json`、`pve.json`、`pve-memory-source.json`、`resource-timeline-*.json`

原始失败报告和客体 run 保持不变。派生记录不携带认证头或私钥；客体现场原目录含临时凭据，仍应按私有测试资料保存。
