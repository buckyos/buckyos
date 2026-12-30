# 50 万档快照构建文件描述符耗尽诊断

## 提交和执行边界

上一批存储中途故障矩阵、真实 EIO 和测试入口已提交到 `feature/klog`：`2979ed40a Validate midflight snapshot failures and isolated state storage EIO`。未 push、未提 PR。本轮 FD 修复和诊断回归留在工作区，尚未提交。

本轮读取两个保留现场，并对专用 VM 106 做只读核查：systemd 退出状态/NOFILE 限制、失败时间窗口内的内核日志、原 run 的 SST 数量和 RocksDB OPTIONS。没有停止、启动、prepare、改配置或向 VM 部署二进制，也没有重跑 50 万/小时级负载。原失败报告未改动。结构化证据见 [诊断 JSON](klog-vm-fd-exhaustion-2026-12-30.json)。

## 两份报告不是同一轮

| 报告 | 保存时间 UTC | 记录源码提交 | 结论 |
| --- | --- | --- | --- |
| `vm-3ae5d57256fd` | 2026-12-29 19:50:14 | `753024a7a` | 此前已诊断的造数 append 确认超时，修复记录见 `klog-vm-soak-stall-2026-12-30.md`；不是新一轮重跑结果 |
| `vm-324d8f13f6ec` | 2026-12-30 04:01:25 | `778208431` | 已包含快照读取隔离；本次新故障是打开快照 SST 时 EMFILE，不能继续用旧锁阻塞根因解释 |

新任务运行约 52 分钟，仍在 `offline_write`。客户端记录了 391379 次确认，最高确认序号 391379；总计 391383 次 intent，另有四条在途请求不能据超时认定为未提交。还未完成 500000 条目标、Follower 恢复、最终全历史验证，更没有进入 3600 秒持续负载阶段。`acknowledged_entries_verified=0` 表示最终校验没有执行，不等于确认写入数为零，也不证明数据丢失。

## 根因证据

- 04:01:16，节点 3 首先在 `.snapshot-work/stage-.../payload/000625.sst` 的 random-read open 报 `Too many open files`；节点 1 同秒在自己的 `payload/000329.sst` 报同类错误。两者均记录 Build consistent state snapshot 失败、Raft Fatal、服务退出。
- VM 106 的 systemd 保留状态为 `Result=exit-code`、`ExecMainStatus=1`，退出时间 04:01:16 UTC；有效 `LimitNOFILESoft=1024`、hard=524288。测试窗口内该 VM 内核日志没有 OOM 条目。
- 监控器随后读取已经退出的 PID 53253，`/proc/53253/stat` 消失。这个 ENOENT 是后续表现，不是根因；监控器拒绝将采样缺失算成功的行为正确。
- 状态库、Raft 日志库和 BackupEngine 的 checkpoint 只读 DB 都使用 RocksDB 默认 `max_open_files=-1`。当前使用的 RocksDB 8.10 源码明确将其解释为打开文件长期保留，打开 DB 时预开全部 SST。只读 checkpoint 与活动库并存，不能把单库 SST 数当作整个进程 FD 消耗。
- VM 106 失败后保留的活动 generation 有 493 个 SST，OPTIONS 仍为 `max_open_files=-1`。旧探针未采 FD，不能从退出后文件数倒推故障瞬间的精确峰值；本机复现补足了机制验证。

资源采样中节点 1 RSS 峰值约 412.2 MiB，节点 3 约 378.4 MiB；最低 MemAvailable 分别约 1150.1 / 1154.7 MiB，数据卷仍有 20 GiB 以上余量。systemd 所报 1.3G memory peak 与进程 RSS 口径不同，不将其直接解释为 2 GiB 进程内存耗尽。本次直接错误和确定性复现均指向描述符，而非内存/磁盘不足。

## 修复及诊断改进

Raft 日志库、状态 generation（包括候选恢复库）、BackupEngine 的 checkpoint 只读库统一设 `max_open_files=128`，复用私有常量。只限制 SST 文件缓存，不修改服务 NOFILE 上限，不改变一致性、fsync、安装原子性、网络协议或持久格式。活跃迭代器、WAL/MANIFEST、网络等仍占 FD，这不是全进程硬配额；完整规模下的 IO 代价和 FD 峰值仍需观察。

新增本机子进程回归，在 soft/hard NOFILE 均为 1024 时构造 800 个 SST。旧代码在已有 829 个 FD 时，打开 BackupEngine checkpoint 精确复现 EMFILE。修复后相同夹具造数结束为 157 个 FD，BackupEngine 与 Checkpoint 各三轮构建、安装、完整记录/meta 验证及重开通过；各轮结束 292 个 FD，全部数据库释放后回到初始 10 个。这里只列测量点，不将其当作连续峰值。失败现场保留在 `src/target/klog-validation/fd-regression-state/`；前后日志为 `src/target/klog-fd-before.log` 与 `src/target/klog-fd-after.log`。

资源探针新增 `open_fds`、`nofile_soft`、`nofile_hard` 采样/阶段峰值，`-1` 表示 unlimited，采样前后验证 PID start ticks。异常时保留原错误，再读取本轮 daemon.log 尾部至多 64 KiB，提取有界 Fatal/错误和 systemd 退出状态/限制；诊断失败独立记录，不能覆盖原错误或转为成功。Rust 摘要优先呈现 daemon 失败原因，避免数千字符的资源统计把真正错误截断。没有放宽 timeout、忽略监控器退出或修改通过条件。

## 验证

`src/target/klog-validation/fd-bounded-regression/result.json`：183 passed、0 failed、0 not_run，包含库 141、daemon 31、大状态纯判定 8、本机重启/快照集成 3；其中 FD 回归包含两种策略各三轮，不是跨 VM 负载。最终 Rust/Python/TOML 源码摘要与报告一致。

Python 工具 86 项通过，含真实本机进程 FD/有效限制采样、有界 Fatal 提取、诊断失败保持原错误及无限限制统计；日志 `src/target/klog-fd-python.log`。两个 package 的 fmt 检查、Clippy all-targets 和 git diff 检查通过；Clippy 仍有既有告警，见 `src/target/klog-fd-clippy.log`。

没有新增依赖、共享类型、配置项、协议、落盘格式、服务安装或 scheduler 接入。内部快照、规模/资源和覆盖手册已同步；公开中文文档仍准确描述 klog 未接入内核，SDK/cmd_skills 没有对应内部探针入口，无需改动。完整 workspace 测试、系统 build/DV、完整 50 万及小时级 VM 验收未运行。

## 下一轮

先按 `design/klog/scale-soak.md` 重新构建并用 `prepare_vm_drills.py` 同步新二进制及探针；目前 VM 尚未更新，不要仅重跑旧命令后期待修复生效。先执行 `vm-large-state-500k`，通过完整追赶和历史校验后再执行 `vm-soak --seed-entries 500000 --duration-seconds 3600 --rate-per-second 10`。保留新目录中的 FD/NOFILE、RSS/MemAvailable、临时盘、延迟和全历史证据。两次原失败现场继续保留，不用后续成功覆盖。
