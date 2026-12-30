# 50 万条准入、持续负载与故障域演练

## 当前交付范围

`vm-large-state-500k` 执行 50 万条初始日志的跨 VM 快照追赶；`vm-soak` 在初始造数、快照追赶及全量校验后，继续运行指定时长的持续负载，再核对全历史。两者均为显式选择的 manual/ignored 场景，复用 `run_vm_drills.py`。完整 50 万条与小时级长跑由操作者手动运行，不在普通单测中自动执行。短验收不能代替这两项完整验收。

2026-12-30 的 `vm-440fad4b358f` 已完成一次 50 万条初始规模验收：三副本全量核对 521459 条日志、976 个 meta 键与 revision 1312，资源及恢复后新请求幂等通过；旧快照锚点超过 TTL，明确未验证。该轮不包含一小时持续负载；详细证据与下一步见 [验收核查](../../notepads/klog-vm-500k-acceptance-2026-12-30.md)。

当前实验室只有 PVE `192.168.1.56` 的一个物理节点，三个专用 VM 均为 2 vCPU、2 GiB RAM、16 GiB 系统盘和 32 GiB 数据盘，共享宿主与 local-lvm。读取到的内存和磁盘余量仅代表本次准入时刻，每次执行都重新检查。

## 预算与准入

| 项目 | 50 万档 / 长跑 |
| --- | ---: |
| 最低 MemAvailable | 1280 MiB |
| 数据卷最低可用 | 16 GiB |
| live DB / WAL 余量 | 4 GiB |
| 共享快照临时预算 | 8 GiB |
| guest 现场文件余量 | 2 GiB |
| 磁盘安全余量 | 2 GiB |
| 单份快照上限 | 2 GiB |
| 运行时 RSS 停止阈值 | 大于 1536 MiB |
| 运行时 MemAvailable 停止阈值 | 小于 256 MiB |
| 运行时卷余量停止阈值 | 小于 1 GiB |

单份 2 GiB 和临时 8 GiB 复用产品已有默认限额，只写入测试配置，不修改生产默认值。16 GiB 准入为四项磁盘余量之和；不是预分配，也不是操作系统磁盘配额。既有本地 50 万条流式状态库测量的 VmHWM 约 118 MiB，不能直接当作真实 daemon 的内存需求，因为后者还有 Raft、HTTP、去重及多个 RocksDB 生命周期。现有 VM 可以进入带停止条件的首次受控试跑；若实测触发内存阈值，应保留现场，按证据将专用 VM 调到 4 GiB 后另起一轮，不通过降低阈值继续运行。

测试开始前还验证客体身份、独立卷 UUID、时钟、普通用户、没有其他 run owner 和没有进行中的包更新。`--preflight-only` 只读检查，结果为 `preflight_passed`、`validation_executed=false`，不会启停 daemon、暂停 APT 或清理任何 run；它不代表负载测试通过，也不检查部署二进制是否与当前源码构建一致；该检查在实际测试启动时执行，预检报告会标记 `binary_verification=not_checked`。

快照策略仍每 5000 条触发、保留 1 条日志。50 万档/长跑的安装 RPC 超时为 300 秒，追赶观察最多 600 秒，最终应用排空最多 600 秒；业务请求仍使用原有 30 秒结果确认上限，不因长跑放宽单请求语义。造数上限 7200 秒，恢复并发日志最多 131072 条；单场景总上限 9000 秒，长跑场景另加指定持续时长。采样器使用相同上限，最外层 runner 再留 150 秒收尾。

## 手动执行

以下命令从 `~/work/buckyos-klog` 根目录执行。输出目录默认使用新的 UUID；显式 `--output` 必须指定尚不存在的目录。

```bash
export CARGO_INCREMENTAL=0
export CXXFLAGS='-include cstdint'
export CARGO_BUILD_JOBS=6

cargo test --offline --manifest-path src/Cargo.toml \
  -p klog -p klog_daemon --no-run

uv run --no-project --offline python src/kernel/klog_daemon/tools/prepare_vm_drills.py \
  --inventory src/target/klog-lab/lab-104-106/inventory.json \
  --daemon-bin src/target/debug/klog_daemon

uv run --no-project --offline python src/kernel/klog_daemon/tools/run_vm_drills.py \
  --inventory src/target/klog-lab/lab-104-106/inventory.json \
  --scenario vm-large-state-500k --preflight-only

uv run --no-project --offline python src/kernel/klog_daemon/tools/run_vm_drills.py \
  --inventory src/target/klog-lab/lab-104-106/inventory.json \
  --scenario vm-large-state-500k --pause-updates

uv run --no-project --offline python src/kernel/klog_daemon/tools/run_vm_drills.py \
  --inventory src/target/klog-lab/lab-104-106/inventory.json \
  --scenario vm-soak --seed-entries 500000 \
  --duration-seconds 3600 --rate-per-second 10 --pause-updates
```

本机 rustc 1.101.0 已在既有增量缓存上复现 `encountered incremental compilation error` / `Found unstable fingerprints for evaluate_obligation`。上述 `CARGO_INCREMENTAL=0` 用于避开增量编译 ICE，不需要删除整个 target；构建、prepare 和运行必须在同一组导出变量下执行，因为运行入口还会再次构建。新终端须重新 export。先确认 Cargo 构建成功，再执行 prepare，避免同步旧产物。

修改服务代码或改变构建环境后，先执行上面的同范围构建与 prepare，再开始负载；`cargo test --no-run` 只构建，不运行测试。prepare 会同步去除调试符号后的二进制、回读校验三个 VM 的摘要，要求实验环境无人占用，不删除历史 run 数据。`run_vm_drills.py` 会重新构建并要求本机与 VM 二进制完全一致，不能只重新运行长跑来替代同步。若两步之间又有服务代码或依赖/构建参数变更，需要重新 prepare。

出现 `not_run` 时先看外层 `result.json` 的 `validation_issues`（旧报告看 `validation/result.json` 的 `cases[].reason`）和终端具体原因。`VM N binary differs from the current build` 表示还未开始负载；错误会记录 expected/actual 摘要，应重新构建并 prepare，不绕过版本检查。`validation_executed=true` 仅表示调用了子验证入口，不表示造数或长跑已经开始。

出现 `failed` 时同时检查实际阶段。`vm-soak` 先完成造数、Follower 追赶和全量校验，再进入持续时长计时；运行约一小时不代表已跑完一小时负载。append 的 30 秒确认预算到期会保留 `deadline_expired` 事件，包含 phase、sequence、attempt、最近错误及 `outcome=unconfirmed`，摘要同步到结果；未知结果不能算未提交或成功。诊断快照期间的超时，分别比较 capture 持锁、materialize、publish 和 `Reusing current snapshot` 的等待时间；仅看 mutation 计时不足以排除 Raft worker 的间接阻塞。

可在本机已有的 tmux 会话中执行。每次只运行一个占用这三台 VM 的场景；不要与已有网络/磁盘故障脚本并发。Ctrl-C 或向 runner PID 发送 SIGTERM 会停止子进程并执行归属清理、恢复 APT 定时器；SIGKILL、控制机掉电或失联无法保证 finally 完成，此时保留现场和 owner，先诊断再恢复，不手工删除 owner 强行开始下一轮。

`--pause-updates` 只暂时停止两项 APT timer，先保存原状态，最后按原状态恢复。发现包更新服务已经运行就拒绝启动，不强停包更新。未带此参数时不会改 timer；长时间运行可能受正常系统更新影响。只读准入即使同时传此参数，也不会暂停 timer。

## 长跑参数与统计

- `--duration-seconds`：60–86400，默认 3600。从初始造数、追赶和全量校验完成后开始计时，不包含准备阶段。
- `--seed-entries`：20000 / 100000 / 500000，默认 500000。长跑统一使用 50 万档资源准入和预算。
- `--rate-per-second`：1–50，默认 10。是请求发起速率上限，慢请求和检查窗口会降低实际吞吐；不会补发错过的 tick 形成突发流量。
- 准入要求 `seed_entries + 131200 + duration_seconds * rate_per_second + 2 <= 1000000`，为初始状态、最多追赶追加、128 条对照写入、1 条恢复后新请求幂等探针、持续写入及 1 条 tick 边界余量预留边界。24 小时、50 万种子可用 4 次/秒；4 小时、50 万种子可用 10 次/秒。不接受会越过 100 万条上限的组合。

三类 RocksDB 实例的 SST 文件缓存已设为有界值；资源探针记录 daemon 的 FD 数和 NOFILE 软/硬限制，异常时附加本轮 daemon Fatal 与 systemd 退出原因。重跑前必须重新构建并 prepare 同步二进制和探针；本机 1024 FD 回归不代替 50 万/小时级验收，见 [描述符耗尽诊断](../../notepads/klog-vm-fd-exhaustion-2026-12-30.md)。

每 30 秒保留一个窗口，含成功/失败延迟直方图、确认写入数、错误计数、三个节点的资源样本、capacity 延迟/状态/预留、Raft 水位和 readiness。窗口检查更新同一 meta 键的 CAS，拒绝旧版本重写，并立即重试最新日志 request ID 验证去重。检查和重试时间计入持续阶段，不将目标速率当作已达到吞吐。

初始追赶沿用全部日志字段和 meta/CAS 历史模型；长跑结束后再次分页核对每条日志、每个 meta 值/版本。窗口不得没有成功写入；时长不足、未知请求结果、历史不一致、缺少采样或任何资源阈值触发均不能通过。去重使用当前窗口的新请求，不声称五分钟 TTL 之外永久幂等。恢复后的归档锚点检查在全量扫描前执行，按首次请求到重试完成的年龄保留 30 秒安全余量。年龄达到 270 秒时不重试旧请求，明确记录快照去重未验证；2 万快速场景仍将其作为失败门槛，较大规模允许继续全量历史与资源验收，但报告和终端必须显示 `fresh_only_snapshot_window_unverified`。所有规模另用新序列验证恢复节点与另一节点的幂等重试，20 秒内须返回同一 ID；该新记录纳入最终全量扫描。这验证恢复后的客户端行为，不代替已过期快照锚点的证明，详见 [大状态判定](vm-large-state.md)与[本轮诊断](../../notepads/klog-vm-dedup-window-2026-12-30.md)。

本轮持续负载不主动截断日志，数据量会随确认写入增长，实际增长上限为 100 万条。它可以观察去重 GC、快照、内存和磁盘趋势；固定保留水位下的 retention 长跑需另建对应的过期历史模型，不把此场景冒充 retention 稳态验收。所有时长和负载都有限，延迟桶固定大小，窗口数量最多约 2881；控制端历史模型最多 100 万条，只保留 ID/序列映射。

## 结果交接

入口结束打印输出目录。后续分析优先提供以下文件：

- `result.json`：测试/准入状态、参数、退出原因、清理和 APT timer 恢复结果。退出码 0 表示对应操作完成，1 为失败，2 为未执行；只读准入的状态单独区分。
- `measurements.json`：存在时包含 `large-state.json`、`soak.json` 及三台 VM 的资源分阶段汇总，不复制节点配置和私钥。
- 失败时提供 `runner.log` 和 `validation/result.json`，需要时再查看所指向的私有原始现场。

`soak.json` 运行中只更新 `running` 状态、窗口计数及最近窗口，避免反复重写全部历史；窗口逐条写入 `soak-windows.daemon.log`。只有完整时长和历史验证完成后才一次性写入含全部窗口的紧凑 JSON 并标记 `passed`；交接收集器每份输入上限 64 MiB。最终总判定以最外层 `result.json` 为准，后续资源清理失败不能因内层测量通过而视为成功。成功和失败都保留完整 state 及 guest run，其中含临时认证材料，不能把整个目录公开上传。

## 独立故障域的分级安排

| 层级 | 现有环境可做什么 | 验收边界 |
| --- | --- | --- |
| 客体内故障 | 已有的 peer 分区/netem、私有镜像只读/EIO/ENOSPC、进程 SIGKILL | 覆盖协议与节点恢复逻辑；宿主内核、存储和电源仍共享 |
| 单 VM 突然消失（下一步） | 从 PVE 控制面硬停专用 Follower，再硬停专用 Leader；保留多数派写入并校验原 VM 启动后的全历史 | 模拟客体掉电与内存丢失；宿主页缓存/物理存储仍存在，不能等同于硬盘断电 |
| 多数派消失（下一步） | 单独运行两台专用 VM 同时失联/硬停场景，确认未获 quorum 的新写入不报告成功，恢复后核对所有已确认历史 | 验证 fail-closed 和恢复；未知结果保留，不能当作失败请求必然未提交 |
| 存储故障扩展（下一步） | 在已有私有 loop/dm 镜像中增加延迟、间歇 EIO，覆盖 WAL、state、归档不同位置 | 只操作专用镜像；不向真实 local-lvm、共享块设备或宿主根盘注入故障 |
| 三个物理故障域（待环境） | 三台不同物理宿主各一个 voter，独立本地盘，控制端在故障域外；逐台失电、链路中断、单盘故障 | 才能验收任意单宿主失效仍保有多数派；还需检查电源、交换机和存储是否仍共享 |

PVE 文档说明 `qm stop` 会立即结束 QEMU 进程，具有客体硬断电语义；`qm shutdown` 是干净关机，不能互换为同一故障。完整物理断电还涉及宿主/设备缓存，当前同宿主 VM 硬停不覆盖它。[PVE 官方命令定义](https://github.com/proxmox/pve-docs/blob/master/generated/qm.1-synopsis.adoc)

dm-flakey 可提供周期性 I/O 错误，dm-delay 可提供延迟；后续只在已有隔离镜像上使用显式报错模式。静默丢写/数据篡改需要单独的损坏检测和灾备验收，不能混入普通恢复通过结论。[Linux device-mapper 文档](https://docs.kernel.org/admin-guide/device-mapper/dm-flakey.html)

两个物理宿主上按 2+1 分布三个 voter，不能承受任意一台宿主失效；承载两票的宿主失败会丢失多数派。在同一 PVE 上增加嵌套虚拟化或换数据盘也不会形成三个独立物理故障域。本轮只安排方案，没有执行宿主或 VM 硬停，也没有改 PVE 网桥、共享存储或其他业务 VM。

后续硬停脚本应先校验 VMID/name/磁盘 UUID/run owner，保存 PID/boot ID 与所有确认请求，带超时和恢复回读；逐例独占实验室，并记录少数派不可用时间、多数派写入窗口、未知结果、追平时间及最终清理。对独立硬件的真实断电，应在专用环境和备份/恢复验证就绪后单独安排。

## 对应实现

- `src/kernel/klog_daemon/tests/cross_vm/large_state.rs`
- `src/kernel/klog_daemon/tests/cross_vm/soak.rs`
- `src/kernel/klog_daemon/tools/{run_vm_drills,prepare_vm_drills,vm_resource_probe}.py`
- `src/kernel/klog_daemon/tools/tests/{test_vm_drills,test_vm_resource_probe}.py`
- `src/kernel/klog_daemon/validation.toml`

## 单独的本机清理型长跑

本页 `vm-soak` 仍保留增长型负载和零 retention 水位契约。持续消费、retention/GC、重复快照追赶和重启使用新的 [本机清理恢复入口](retention-recovery.md)；它不访问这三台 VM，可以独立执行。短回归没有等待真实 TTL，不能替代手动清理型 soak 的资源趋势和真实 GC 验收。
