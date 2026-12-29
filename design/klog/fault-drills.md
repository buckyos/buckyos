# klog 隔离磁盘故障与跨机演练

## 已实现：有界 ext4 ENOSPC

入口是 `src/kernel/klog_daemon/tools/run_storage_faults.py`。Python 只用标准库，复用统一验证入口和现有三节点夹具，不依赖已安装的 BuckyOS，也不读写 `/opt/buckyos`。

从仓库根目录以普通用户运行：

```bash
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py --run
```

第一条只检查 Linux、工具、至少 2 GiB 可用空间和实际创建私有 mount/network/PID namespace 的权限。需要 sudo、unshare、mount、umount、mkfs.ext4、losetup、ip、findmnt、timeout；sudo 必须非交互可用。缺少条件返回 `not_run`、退出码 2。不会安装工具或调整系统权限。构建依赖须提前缓存；专用入口的构建上限为 120 秒，适合已准备好的测试机。

第二条显式运行故障。入口只在 `src/target/klog-validation/` 下创建新的私有目录，预分配固定 128 MiB 普通镜像文件。仅隔离 worker 通过 sudo 创建命名空间、格式化镜像并挂载 ext4；mount propagation 为 private，网络中只启用 lo。检查镜像大小/属主、三个命名空间、真实挂载点、设备号和文件系统大小后才把挂载证明交给测试。daemon、Cargo 和验证 runner 降回原普通用户运行。不会接受任意块设备或已有输出目录。

测试依次执行：

1. 启动三个已认证 voter，停下一个 Follower，将其完整静止数据复制到测试盘，并以原身份重启、追平。
2. 固定块写入并同步 filler，最多写 128 MiB，必须取得实际 `ENOSPC`。
3. 持续向健康 Leader 写入，要求故障 Follower 的日志同时证明真实 `No space left on device` 和 Raft Fatal，且进程非零退出；写入次数和等待时间都有上限。
4. Follower 退出后，多数派再成功接受 8 条写入。
5. 删除 filler，重启原 Follower；遍历全部分页，将每个副本的 ID/内容与客户端全部成功写入逐项比较。校验身份文件未变、readiness 恢复，并向 Leader 重试原 request ID、验证集群去重结果不变。

结果记录 `KLOG_STORAGE_FAULT_RESULT`，包含实际填充字节、错误、退出码、核对条目数等。去重检查针对当前集群 Leader，不声称单独验证了故障 Follower 晋升后的去重状态。此次场景主要覆盖 Raft WAL 的实际写满错误；不覆盖 Leader 盘满、状态库单独写满、快照 build/install 写满、EIO、只读文件系统、硬件断电或控制器缓存故障。

## 判定、清理与运行边界

`storage-enospc` 在 `validation.toml` 中标记 `manual=true`，不被 `--suite all` 自动执行。Rust 用例标记 ignored；普通 Cargo 明确显示 ignored。统一入口在显式选择该场景时执行 ignored 用例，但没有有效挂载证明会返回 `not_run`，不能报告通过。证明文件是开发夹具的误操作保护，不是针对有权限修改测试代码的用户的安全隔离机制。

worker 有 360 秒总上限，超限再等 10 秒终止；每个 Rust 用例 180 秒。PID namespace 与统一入口负责清理所属子进程。worker 卸载后，外层再只读检查镜像没有 loop 关联。只有用例通过、worker 正常结束、挂载已卸载、loop 已释放，最终才算通过并删除镜像。失败或未执行保留镜像、日志和结果；不要直接公开包含临时凭据的失败目录。

命名空间正常销毁可清理本轮挂载。宿主机掉电、强制终止外层入口或内核异常仍可能留下没有最终判定的目录，必须检查挂载/loop 和存活进程后再清理；不把只有中间报告的场景当作通过。镜像硬上限只约束故障卷，健康节点的数据库和构建产物仍在普通文件系统；测试不是全进程磁盘配额。

生产恢复不能从这次自动化夹具推导为无人干预：空间不足时保留原数据并退出，空间修复后可由外部 supervisor 重启、自动追赶。当前 klog 尚未接入系统 supervisor；释放空间、修复介质和决定是否替换节点仍属于运维控制面。永久丢失 quorum 时不能自动重新 bootstrap，见 [恢复运维](recovery.md)。

## 跨 VM：已实现的演练入口

当前实验环境使用三个独立 Linux VM，每台 2 vCPU、2 GiB RAM、16 GiB 系统盘和 8 GiB 可丢弃数据盘。测试二进制在开发机预先构建、strip 到独立文件并逐台核对 SHA-256，不在小 VM 内编译 workspace。三个 VM 总计 6 GiB RAM、72 GiB 虚拟磁盘，不直接复用正在运行完整 BuckyOS 的节点。

同一 PVE 宿主上的 VM 只有独立 OS/进程/虚拟磁盘，底层物理机与存储仍共享。可验证跨 VM 链路和 VM 重启，不能声称通过了物理宿主掉电、独立存储介质或机房故障验收。后一层需要三个独立物理故障域，并重跑相同场景。

当前 peer 使用 HTTP，请求签名不认证响应。实验使用双向认证的 SSH 隧道保护整个 TCP 链路，保留 daemon 四类监听和 admin 的 loopback 限制。每个节点分配全局唯一的 Raft/inter-node/admin/rpc 端口；本机监听自己的端口，通过指向其余节点的本地转发提供其他节点的端口，所有节点看到一致的 loopback 端点映射。节点间每个方向独立建立隧道，严格验证主机密钥，使用专用实验凭据和转发白名单，不转发 SSH agent。管理器另建 admin/rpc 隧道采集结果。实验 sshd 使用客体端口 2222、专用 klog-peer 账号和限定到本机 Raft/inter/admin 的 permitopen；管理 SSH 使用端口 22。入口先将当前 Cargo 构建产物 strip 后的 SHA-256 与三个已部署二进制比对，不一致返回未执行、要求重新准备，再检查客体标记、数据盘 UUID、普通用户、NTP、时钟偏差上界不超过 2 秒及归属锁，再启动集群。Raft 启动、成员形成、readiness、三节点写入转发及后续恢复共同验证链路；不把端口监听或进程启动成功当作集群可用。

网络故障仅针对实验隧道的专用端口/地址或客体内专用网络，管理 SSH 保持独立可达。不得在 PVE 的 vmbr0 或现有 VM 的共享网卡直接施加全局丢包、停网或填盘。SSH 的重连、keepalive 和 TCP 队头阻塞影响恢复时间，必须记录；这套结果也不代表未来原生安全传输的性能。

| 顺序 | 场景 | 必须留证的判定 |
| --- | --- | --- |
| 1 | 环境与三 voter 基线 | 二进制摘要一致、时钟偏差满足认证窗口、唯一 bootstrap、独立身份/数据盘、全方向隧道、readiness；从零部署并全量比对内容 |
| 2 | 单 Follower 进程退出 / VM 重启 | quorum 写入持续成功，原身份恢复，全部确认数据和幂等重试一致 |
| 3 | Leader 退出 / VM 重启 | 新 Leader 形成，失败与未知结果分开，原 request ID 重试收敛，全副本历史一致 |
| 4 | 对称 / 非对称分区、延迟、丢包 | 少数派不能确认新写，恢复后自动收敛；故障确实作用于指定方向且不影响管理通路 |
| 5 | 隔离数据卷 ENOSPC、只读、EIO | 错误传播与健康状态正确，多数派行为明确；修复后原身份恢复或按显式成员替换计划处理 |
| 6 | 大状态 purge 后快照追赶与中断 | 分批历史校验、快照预算和峰值空间、恢复时间、业务写延迟；不以 max ID 一致替代完整内容核对 |

当前 `cross-vm-recovery` 场景实际覆盖三 voter 从空目录启动、Follower/Leader SIGKILL、Leader 所在 VM 重启，以及切断一个节点全部入向/出向认证隧道后的恢复。每次故障期间健康多数派确认 8 条新写；分区少数派必须不 ready 且新写不得成功，只接受 Timeout/Unavailable/NotLeader/LeaderUnavailable 这些预期错误。恢复后使用原 request ID 收敛结果未知的请求，并将所有副本的 ID/内容与全部已确认请求逐条分页比对。当前固定小规模日志场景共 57 条确认记录，不是通用线性一致性检查器，也不覆盖 meta 历史。

身份检查保持 cluster/node/bootstrap/DID/schema/stores_ready 不变，并要求重启后 initialized=true；首次入群的 initialized 标记可在第一次重启时由 false 变成 true，这不属于换身份。VM 重启必须观察到管理连接失效及新的内核 boot ID，不能把启动命令成功当作已重启。

### Raft 转发段非对称与 netem

`cross-vm-network` 在新的三 voter 集群中先写入 24 条基线日志，再依次执行：

1. 当前 Leader 到两个 peer 的本地 Raft 转发连接单向黑洞。只匹配到 peer 的目标端口，实际 TCP 探测必须失败，两个 peer 主动连接原 Leader 必须仍成功；多数派选出其他 Leader 并确认 8 条写入，故障仍在时全副本追平。
2. 一个方向的 Raft 转发连接增加每包 30±5 ms 延迟。对比 5 次 TCP 建连加 HTTP 响应探测的中位数，至少增加 20 ms；这是注入生效检查，不是业务 RPC 延迟或 RTT 基线。故障期间确认 8 条新写。
3. 同类连接随机丢包 10%，内核必须记录实际 packets/drops，不能只有配置成功；故障期间再次确认 8 条新写。
4. 单独再注入一次黑洞，不发送 clear，等待客体 systemd 定时器自行撤销；必须读回 watchdog 恢复证据、真实丢包计数以及恢复后的连接和完整数据。

每阶段核对全部已确认日志的 ID/内容，最终共 48 条；重试第一条 request ID 必须返回原 ID。全部 daemon PID、VM boot ID 和持久身份保持不变，证明网络恢复过程中未靠重启服务或 VM 过关。允许 Raft 选主变化，只放行既定瞬态错误；8 条确认写入有整体 60 秒上限。未确认请求只用同 ID/内容重试。

注入位置严格限定在 `lo` 上、SSH 加密前的 Raft TCP 转发段，匹配 127.0.0.1 和所选 `4100x` 端口。黑洞只匹配 dst_port；延迟/丢包同时匹配该连接的 src_port/dst_port。反方向独立发起的 Raft 连接仍可用，不能把它等同于物理网络 IP 单向故障。admin/rpc、管理 SSH 22、实验 SSH 2222 不匹配这些规则。`lo` 的 prio 默认将其他流量送入无 netem 的 band；物理网卡 qdisc 前后对比必须相同，不操作 PVE 网桥或已有 BuckyOS 节点。

worker 先校验专用客体身份、run 归属和唯一默认 noqueue，再在临时 network namespace 试建规则；发现已有 qdisc 或故障状态直接拒绝接管。写入归属状态并先挂 systemd 定时器，再装规则；120 秒触发撤销，timer AccuracySec=1s，实际执行仍受客体调度影响，不是硬实时保证。正常清理、Rust 错误收尾和外层 finally 都优先撤销本轮规则，再停止服务、释放 owner；未知 qdisc、网络撤销失败不能释放归属或报告通过。硬杀控制端后，客体定时器可独立撤销规则；这不保证同时关闭远端服务。客体整体挂起、systemd 失效等仍需人工处理。

当前对称分区通过停用四条有向隧道实现。新增 netem 结果补充了内核 TCP 故障，但不代表物理 NIC、WAN 或未来原生安全传输的性能。跨 VM ENOSPC/只读/EIO、大状态快照压力与物理宿主断电仍待补齐。

### 使用与结果

已有三个专用客体和经可信 PVE 通道核对的 SSH 主机密钥后，准备私有 inventory：`ssh_config` 指向管理 SSH 配置；`nodes` 按 node_id 1/2/3 排序，每项包含 vmid、host（IP）和 data_uuid。inventory 同目录还需有经可信通道核对的 `known_hosts`，同时覆盖管理端口 22 和实验端口 2222。每个客体需有匹配的 `/etc/klog-lab.json` 和挂载到 `/var/lib/klog-lab` 的独立 ext4 卷。入口不创建 VM、不格式化磁盘，也不自动接受未知 SSH 主机密钥。

```bash
uv run --no-project --offline python src/kernel/klog_daemon/tools/prepare_vm_drills.py --inventory src/target/klog-lab/lab-104-106/inventory.json --daemon-bin src/target/debug/klog_daemon
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_vm_drills.py --inventory src/target/klog-lab/lab-104-106/inventory.json
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_vm_drills.py --inventory src/target/klog-lab/lab-104-106/inventory.json --scenario cross-vm-network
```

准备入口为专用客体配置有限转发的 sshd、每个方向独立的 SSH service 及二进制，安装步骤通过客体 sudo；daemon、隧道客户端与负载以普通用户运行，专用 sshd 由系统托管。运行入口复用 `run_validation.py` 的构建/发现/结果判定，单例最多 900 秒、构建 120 秒、外层总上限 1050 秒。`cross-vm-recovery` 与 `cross-vm-network` 标记 manual/ignored，常规 `all` 不运行；没有 `KLOG_VM_INVENTORY` 时显式选择会返回 not_run。正式留证使用外层入口，以获得远端清理兜底。

每轮用随机 run ID 创建全新目录，并原子取得每个客体的 `active-run` 目录锁；已有锁时拒绝接管。正常/错误退出先撤销本轮 netem，再停用本轮 daemon 与主动隧道，保留数据目录；外层在超时/中断后再次按 owner 校验清理，不能停其他 run 的服务。连接不可达、owner 不符或清理失败均报告失败并保留证据，不算通过。硬杀外层入口或管理网络长期中断仍可能留下运行中的远端服务，需要持有相同 run ID 的管理员核对后清理；不自动删除数据或未知归属锁。

客户端日志同步保存请求 ID、完整内容、开始/结束时间及 intent/acknowledged/unconfirmed 分类；未知结果只用原 ID 重试。报告保留阶段、退出信号、boot ID、全量比对条数、远端目录、daemon/隧道日志及清理结果。成功后本地临时 klog 私钥由统一入口清理，远端实验数据与凭据保留供复查，目录不可公开上传。专用 SSH 配置、管理及 peer 密钥保存在私有 lab 目录；清理 Cargo target 前需保存实验配置，或通过 PVE 与原管理账号重新配置。

完整 BuckyOS 多 OOD 仍需系统身份/配置供应、托管和消费者接入，`multi-ood` 在统一清单中保持 planned/not_run；独立 daemon 的跨 VM 成功不能代替系统或物理故障域验收。

## 后续阶段与晋级条件（规划）

以下是下一轮工作，不属于当前通过范围。三台 VM 共享底层 PVE/存储，先在现有资源内建立可复跑的功能证据，再扩大状态和故障域。

| 顺序 | 配置与资源边界 | 验收与晋级条件 |
| --- | --- | --- |
| 1：跨 VM 磁盘错误 | 先 Follower，再 Leader；在数据卷内新建固定大小普通镜像，私有 mount namespace 挂载；128 MiB 起步的 ENOSPC，独立镜像只读 remount，独占 loop 上通过具名 dm-error 注入 EIO。不得改系统盘、整块数据盘或其他 run 的映射 | 实际 errno/内核日志、错误传播、readiness/Fatal、故障多数派行为、已确认数据/幂等保持；先修复介质，再由夹具显式重启；无法可靠复原时保留现场，不自动 bootstrap |
| 2：更多存储位置 | 按 Raft WAL、状态库、snapshot build/install 分开注入；先单节点单位置，再增加场景，镜像、loop、dm 和命名空间都有归属、容量与超时约束 | 旧 generation/快照仍可读、候选状态不半提交、空间预留释放、进程退出/只读拒绝行为与设计一致；每例通过才进入下一位置 |
| 3：跨 VM 大状态 | 2 万→10 万→50 万条，每条 1 KiB，另加 meta/CAS/幂等历史；暂停 Follower，持续写至确实 purge 后再恢复，必要时中断 install。每档先计算 live DB、候选 generation、收发归档、WAL、保留现场和安全余量 | 必须有实际快照 install/purge 证据；分页/分批全内容核对；采集各 VM RSS、磁盘峰值、共享临时预算、积压/追平时间和并行业务成功/失败延迟。预算或内存余量不足就停在当前档，不自动扩盘或以 OOM 作为基线 |
| 4：稳定性与独立故障域 | 固定种子/配置多轮复跑后再安排数小时长跑；增加独立物理主机、存储或网络故障域后重跑 | 先建立分布，再定吞吐/P99/恢复 SLO；长期无增长泄漏、无确认数据丢失；同 PVE 的三个 VM 不能给这一层盖章 |

每轮固定记录二进制/源码摘要、节点与磁盘身份、注入位置、实际故障证据、完整客户端历史、恢复方式和清理结果。网络暂时异常可由 Raft 自动收敛；存储空间、只读和 EIO 的修复通常需要外部运维动作，测试脚本自动执行这些动作不等于生产系统已支持无人值守恢复。

## 对应实现

- `src/kernel/klog_daemon/tools/run_storage_faults.py`
- `src/kernel/klog_daemon/tools/tests/test_storage_faults.py`
- `src/kernel/klog_daemon/tests/storage_faults.rs`
- `src/kernel/klog_daemon/tools/run_validation.py`
- `src/kernel/klog_daemon/validation.toml`

- `src/kernel/klog_daemon/tools/prepare_vm_drills.py`
- `src/kernel/klog_daemon/tools/run_vm_drills.py`
- `src/kernel/klog_daemon/tools/tests/test_vm_drills.py`
- `src/kernel/klog_daemon/tests/cross_vm.rs`

- `src/kernel/klog_daemon/tools/vm_network_fault.py`
- `src/kernel/klog_daemon/tools/tests/test_vm_network_fault.py`
- `src/kernel/klog_daemon/tests/cross_vm/network.rs`
