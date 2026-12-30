# 跨 VM 大状态快照追赶

## 当前范围

`vm-large-state-20k` 与 `vm-large-state-100k` 是显式选择的 manual/ignored 场景，复用三个专用 VM 的身份、认证隧道、归属锁、失败留证与清理入口。只验证独立 klog daemon，不涉及完整 BuckyOS/多 OOD 接入。现有 VM 共用 PVE/底层存储，不能代表独立物理故障域。

```bash
CARGO_INCREMENTAL=0 CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_vm_drills.py --inventory src/target/klog-lab/lab-104-106/inventory.json --scenario vm-large-state-20k
```

10 万档将上述 `--scenario` 改为 `vm-large-state-100k`，不会从 2 万档自动晋级。

先准备与当前构建摘要一致的 daemon，并按[故障演练](fault-drills.md)安排专用客体更新维护窗口。调用方以普通用户运行；peer service 的启停通过既有 sudo，采样器与 daemon 使用普通用户。不安装依赖、不扩大 VM 配置、不清理历史现场。入口为两个场景保留成功的完整本地 state 目录，包含临时凭据，不能公开上传。

## 资源准入与边界

每台开始前要求至少 1 GiB MemAvailable，并按显式规模检查数据卷余量。未知规模拒绝执行。准入为保守实验预算，不是存储增长预测。

| 配置 | 2 万条 | 10 万条 |
| --- | --- | --- |
| 最少数据卷可用 | 3 GiB | 4 GiB |
| live DB/WAL 余量 | 512 MiB | 1 GiB |
| 单份快照上限 | 128 MiB | 256 MiB |
| 共享快照临时预算 | 512 MiB | 1 GiB |
| 现场文件余量 | 512 MiB | 512 MiB |
| 安全余量 | 1.5 GiB | 1.5 GiB |
| 离线阶段造数时限 | 240 秒 | 700 秒 |
| 恢复并发阶段最多追加 | 3968 条 | 32768 条 |

两档均使用产品默认 3 MiB 原始网络分块（二进制帧受 8 MiB body 限制）。Raft 每 5000 条已应用日志触发快照、保留 1 条已在快照内的日志、purge batch 1；心跳 250 ms、选主 1000–2000 ms、安装超时 30 秒。它们是本场景固定配置，不代表产品默认配置。业务请求/查询预算和默认认证容量保持不变。

`vm_resource_probe.py` 在 guest 上每 100 ms 读取实际 daemon PID 的 VmRSS/VmHWM、系统 MemAvailable、整个数据卷余量和本轮数据目录。记录 PID start ticks/boot ID，PID 重用、缺失采样字段、未知 phase 或读取错误均失败。RSS 超过 1.5 GiB、MemAvailable 低于 256 MiB、卷余量低于 1 GiB 时失败；控制端检查采样进程是否提前退出，停止负载并进入清理。采样器最多运行 900 秒，归属变化时退出；这是实验停止条件，非内核内存/磁盘硬配额。

采样分别记录目录逻辑字节、按 inode 去重的实际分配块、Raft 日志库（含 WAL）、活动 generation、非活动 generation、`.snapshot-work`、快照目录和接收/发布暂存文件，并记录同一采样时刻非活动 generation、work、staging 的逻辑字节合计。非活动 generation 可能是候选或待删旧库，不能单凭这个分类声称全部都是候选。并发 rename/删除和短于采样周期的瞬时峰值可能被遗漏，采样峰值是下界；VmHWM 是进程生命周期峰值，不是某 phase 的独立峰值。

另通过认证 capacity 入口记录当前预留及进程最高预留，同时记录 state.status 和请求延迟。busy/timed_out 表示状态库采样暂不可用，仍校验返回的独立空间预算；error 或 HTTP 失败直接使测试失败。客户端五秒超时保持不变。预留峰值必须大于零且不超过配置；已发布快照仍计费，所以结束时不要求总预留为零。恢复后要求暂存项及非活动 generation 的实际逻辑字节收敛为零。物理目录计量与预留额度分别报告，不能互相代替。

资源采样还记录目标 daemon 的 `open_fds`、`nofile_soft` 和 `nofile_hard`（`-1` 表示 unlimited），并纳入阶段峰值。读取前后都核对 PID start ticks，拒绝 PID 重用。FD 数是采样观测，不是连续峰值保证；不通过提高服务限制来隐藏增长。

采样异常保留原始错误，同时读取本轮 daemon 日志末尾至多 64 KiB，保存至多六条各 2000 字符的错误，以及 systemd 退出状态和有效 NOFILE 限制。报告摘要优先显示 daemon Fatal 原因；只有 `/proc/<pid>/stat` 消失只能证明进程消失，不能直接推断 OOM。诊断读取失败另记，不覆盖原始错误，也不使失败转为成功。

## 工作负载和判定

1. 初始写 128 条日志、1000 个 meta 键，在所有副本完成逐页核对。日志消息恰为 1024 字节，由固定种子生成非重复可打印内容；JSON 传输和字段开销不包含在 1 KiB 内。meta 初始值也是 1 KiB。
2. 切断选定 Follower 的四条入向/出向 peer 隧道，保留管理通路和进程。健康多数派继续写满所选的 20000 或 100000 条日志，并执行第一组 32 个键的 CAS 历史。必须看到 Leader 的 snapshot index 不落后造数完成后的实际 Raft applied 超过一个 5000 条间隔、purge 已超过 Follower 原 applied，且 Follower applied 未移动。
3. 写 128 条恢复前对照日志；与恢复并发阶段均为 4 个客户端，每次调用结束后等待 20 ms。批量造数每次等待 10 ms；发送率受 RPC 时长影响，不是固定吞吐。使用现有固定桶延迟直方图，统计成功和失败；原始请求/结果另外落盘，规模及重试次数有上限。
4. 恢复隧道，同时持续业务日志写入与第二组 32 个键的 CAS 竞争。日志至少持续 3 秒且覆盖追赶观察窗口；追加上限分别为 3968 / 32768 条、追赶最多 120 秒、单请求最多 128 次且总重试窗口 30 秒。可重试错误只放行 Timeout/Unavailable/NotLeader/LeaderUnavailable/Overloaded，用原 request ID/内容重试；其他错误或预算耗尽直接失败。meta 保留原 expected_revision/内容，可重试的 LeaderUnavailable/NotLeader/Overloaded 有界重试。可能提交的 put/delete 遇到 Timeout/Unavailable 时，先以 strong_read 查询该键及全局 revision：只有完整前态且全局版本未变才重试；精确后态且版本仅前进一次才确认提交；并发竞争中读到另一候选值时确认落败。重试后的 VersionConflict 只有此前存在未知结果才进入读回确认，不直接合成为成功。读回发现额外变更、错误键/版本或不完整页面立即失败；最多 128 次、间隔 250 ms，含读回的整体窗口 30 秒。原始超时、读回内容和确认方式分别留证，报告单列读回确认次数；应当被拒绝的 stale/ABA 操作仍要求收到明确且不可重试的 VersionConflict。它们遇到 Timeout/Unavailable 后，先强一致回读确认原值与全局 revision 未变，再使用相同旧 expected_revision 有界重试；收到明确冲突后再次回读验证不变。任意意外成功、值/版本变化或不可重试错误均失败，不把“未变”的读结果直接当成冲突。整个流程最多 30 秒、128 次写请求，报告单列 conflicts_retried_after_unknown。
5. Follower 必须安装新的大快照（snapshot index 满足同一实际水位下界，并验证 CURRENT_STATE generation 切换），并达到恢复前固定 applied 水位且 ready。恢复时间从开始恢复隧道计量，另记录全部隧道命令返回到观察到追平的时间；包含控制命令/轮询成本，不是内部 install 的纯 CPU/IO 时长。必须有业务写入和 CAS 请求的调用区间与该窗口相交。报告恢复前、整个并发阶段及与追赶窗口重叠部分的延迟，成功/失败分开。
6. 通过恢复后的节点执行第三组 CAS 历史，等待全部副本到达最终固定水位。逐页核对每一条已确认日志的 ID、消息、时间戳、node_id、request_id、level、source 和 attrs；拒绝缺失、额外、重复或倒序项。meta 使用稳定 revision 游标分页，逐 key/value/revision 对照历史模型，并在副本间比较全部字段。旧游标必须返回 CursorStale；身份文件保持不变。快照去重锚点分别为第 1 / 90000 / 490000 条，按首次调用到重试完成的年龄检查产品默认 5 分钟窗口。年龄不足 270 秒时必须实际重试并返回原 ID；请求超时、ID 改变或完成时越过安全窗口均失败。年龄达到 270 秒则不发送旧请求，记录 `snapshot.status=outside_safe_window`。2 万快速场景仍要求该项 verified；10 万、50 万及相应种子的 soak 可继续验证其他性质，但必须明确报告 `fresh_only_snapshot_window_unverified`，不能计为快照 TTL 窗口内去重验收。所有规模额外发起一个新序列，通过恢复节点写入后分别经恢复节点和另一节点重试，20 秒内均须返回同一 ID，纳入历史模型并再次等待副本水位。不会扩大产品 TTL 或复用过期序列制造新数据。

每组 CAS 历史对 32 个独立键执行同 revision 的两个并发 put，必须恰有一个提交、一个 VersionConflict（包含严格读回确认的落败）；旧版本 delete 被拒绝，正确版本 delete 返回原值，按 expected=0 重建后拒绝旧版本 ABA 更新，每四个键最终保留一次删除。全局 revision 必须按已确认变更逐次递增，失败不得消费版本。三组共 96 次竞争、288 次预期冲突，最终 976 个键、revision 1312；实际报告为准，任一不符合即失败。读回确认只适用于这里可穷举的两个候选值、单个 meta 历史执行器和唯一下一版本；不能当作通用客户端重试机制。这是有明确期望的有限历史，不是通用线性一致性检查器。

## 结果与清理

`large-history.daemon.log` 保存调用意图及结果，包含原 payload 和区间；`capacity-history.daemon.log` 保存预算、状态可用性及请求耗时；每个节点保存 `resources.json`、`resource-samples.jsonl`；`large-state.json` 汇总固定水位、追赶时间、延迟、历史计数和预算，catchup 中还包含每节点 capacity_status_counts 与有界直方图 capacity_latency。`large-state.json` 使用报告 schema 2，分别记录 `dedup.snapshot`、`dedup.fresh` 和覆盖范围；统一入口校验完整历史/资源标志、新请求重试及 TTL 证据，不能只凭 Rust 退出码通过。`large-state-progress.json` 在固定水位追平、尾部排空、去重检查及初次全量历史核对后原子更新，始终属于阶段证据，不能代替最终报告。外层 `measurements.json` 同时收集阶段报告，`validation_checks` 和终端保留成功场景的覆盖限制。统一入口记录源代码/二进制摘要和执行判定。采样失败或缺少任一 phase 的数据不能通过。

每轮检查三个节点的快照日志：按需重建至多一次，原 Leader 的复用次数必须大于零；正常 snapshot policy 构建另列 `built_total`，实际安装完成另列 `installed_total`。10 万档中，若首份快照传输/安装期间新策略快照推进 purge，Follower 可能需要再次安装；不能把重复安装与获取时按需重建混为同一计数。报告缺少复用、反复按需重建、无追赶重叠业务或历史不一致均失败。

正常和失败收尾都先要求采样器停止，再停止 daemon/peer 服务，释放 run owner。采样器无法确认停止时保留 owner，外层 finally 再尝试；历史数据与日志保留。资源监控使用本轮目录，不接管其他进程或旧 run。

2 万与 10 万档需分别记录重复轮次，失败轮次不能从结果中删除。50 万与可参数化长跑的手动入口及准入见 [50 万与长跑](scale-soak.md)，完整规模结果仍需实际运行；meta 的任意并发历史、主机断电和独立物理故障域仍需另行准入与验证；本场景不自动晋级，不据少量 P99 或采样峰值制定生产 SLO。

## 连续离线与安装中断

`vm-offline-cycles` 和 `vm-install-interrupt-cycles` 是两个独立的 manual/ignored 场景，调用同一个 `run_vm_drills.py` 入口。它们使用 10 万档的资源准入和快照预算；每次场景只 bootstrap 一次，同一个 Follower 连续恢复三次，身份、业务历史和数据目录沿用。每轮实际停止 Follower 进程并隔离 peer 通路，健康多数派新增 20000 条日志、128 条对照日志和最多 12000 条恢复并发日志；三轮总数上限 96512，不等于三次独立 10 万验收。当前实验数据盘已在线从 8 GiB 扩到 32 GiB，历史文件摘要与 UUID 保持不变；测试入口不会自动扩容或清理旧 run。

每轮都要求 Leader purge 越过离线 Follower 的实际 applied，强制通过快照恢复。Follower 启动后先保持隔离，读取全部旧日志和 meta，核对字段、全局 revision、每键 revision；随后恢复通路，持续并行业务写入与 CAS。每轮分别验证全副本完整历史、readiness、持久身份、request ID 去重、generation 更新及 scratch/staging/非活动代归零。meta 键范围每轮不同，共 288 组竞争、864 个明确冲突；正确完成时全局 revision 为 1936，保留 928 个 meta 键。结果按轮落盘，后一轮失败不抹掉前一轮证据，也不能把部分完成报告为整个场景通过。

安装中断场景在恢复通路前启动 `vm_snapshot_interrupt.py`。观察器只接管当前 run 的普通用户 daemon，核对 VM 标记、挂载 UUID、run owner、实际可执行文件、进程环境和 PID start ticks。看到新的非空候选 generation 后发送 SIGSTOP，等待进程停止，再确认 CURRENT_STATE 仍指向旧代并记录候选目录、RSS 和临时空间。没有捕获到窗口、指针已切换、PID 或归属变化均失败；不靠固定等待时间假定安装正在进行。

控制端确认现场后先结束本段资源采样、重新隔离 Follower，再让观察器发送 SIGKILL，核对 systemd 的退出信号为 9。以原身份启动后，在网络仍隔离时逐项验证完整旧状态；通过后才接回多数派，完成新一轮快照追平与完整历史验证。三轮均要求真实捕获和终止。这里只覆盖候选代出现到指针发布前的进程终止；指针发布前后精确边界由本地子进程原子性回归覆盖，不据此声称验证了 VM 断电或存储断电。

每次有意停止或重启前结束对应采样段，完成报告和带 unix_seconds 的原始样本按 segment 保留，再绑定新 PID 开始下一段；仍拒绝未计划的采样器退出、PID 重用和缺失数据，不把重启期间伪装成连续 RSS 采样。两台健康节点在离线写入阶段持续采样；安装暂停现场另有资源记录。进程停止、重启与切换采样段期间有明确观测空隙，100 ms 采样峰值仍为下界。SIGSTOP 期间 HTTP 不能响应，不发送 capacity 探测；中断前的目录峰值由采样和冻结现场记录，capacity 预算与延迟统计覆盖重启后的追赶窗口，不能代表被终止进程未观测到的预留峰值。观察器最多等待候选 120 秒、等待控制端 kill 指令 90 秒；异常、取消和捕获超时自动恢复已暂停进程，正常清理及外层 finally 会再撤销所属 run 的暂停。无法确认观察器退出时保留 owner，场景失败。

每轮报告包含造数、对照和恢复并发延迟、追平时间、含中断/旧状态核对的整体恢复时间、业务重叠证明、capacity 状态与延迟、空间预算以及分段资源信息。完整本地 state 和远端 run 均保留；其中有临时认证材料，只将脱敏基线纳入仓库。

## 对应实现

- `src/kernel/klog_daemon/tests/cross_vm.rs`
- `src/kernel/klog_daemon/tests/cross_vm/large_state.rs`
- `src/kernel/klog_daemon/tools/vm_resource_probe.py`
- `src/kernel/klog_daemon/tools/tests/test_vm_resource_probe.py`
- `src/kernel/klog_daemon/tools/run_vm_drills.py`
- `src/kernel/klog_daemon/validation.toml`
- `src/kernel/klog_daemon/tests/cross_vm/snapshot_cycles.rs`
- `src/kernel/klog_daemon/tools/vm_snapshot_interrupt.py`
- `src/kernel/klog_daemon/tools/tests/test_vm_snapshot_interrupt.py`
