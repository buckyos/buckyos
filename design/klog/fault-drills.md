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

当前实验环境使用三个独立 Linux VM，每台 2 vCPU、2 GiB RAM、16 GiB 系统盘和 32 GiB 独立数据盘。测试二进制在开发机预先构建、strip 到独立文件并逐台核对 SHA-256，不在小 VM 内编译 workspace。三个 VM 总计 6 GiB RAM、144 GiB 虚拟磁盘，不直接复用正在运行完整 BuckyOS 的节点。

同一 PVE 宿主上的 VM 只有独立 OS/进程/虚拟磁盘，底层物理机与存储仍共享。可验证跨 VM 链路和 VM 重启，不能声称通过了物理宿主掉电、独立存储介质或机房故障验收。后一层需要三个独立物理故障域，并重跑相同场景。

当前 peer 使用 HTTP，请求签名不认证响应。实验使用双向认证的 SSH 隧道保护整个 TCP 链路，保留 daemon 四类监听和 admin 的 loopback 限制。每个节点分配全局唯一的 Raft/inter-node/admin/rpc 端口；本机监听自己的端口，通过指向其余节点的本地转发提供其他节点的端口，所有节点看到一致的 loopback 端点映射。节点间每个方向独立建立隧道，严格验证主机密钥，使用专用实验凭据和转发白名单，不转发 SSH agent。管理器另建 admin/rpc 隧道采集结果，本地端口复用夹具的空闲端口分配，转发到客体固定端口并关联正确的签名接收者；必须观察 SSH 子进程存活及两个监听已就绪，失败时有界重试。重启 VM 后重新分配控制端口。实验 sshd 使用客体端口 2222、专用 klog-peer 账号和限定到本机 Raft/inter/admin 的 permitopen；管理 SSH 使用端口 22。入口先将当前 Cargo 构建产物 strip 后的 SHA-256 与三个已部署二进制比对，不一致返回未执行、要求重新准备，再检查客体标记、数据盘 UUID、普通用户、NTP、时钟偏差上界不超过 2 秒及归属锁，并检查 apt 更新服务均已退出，再启动集群。Raft 启动、成员形成、readiness、三节点写入转发及后续恢复共同验证链路；不把端口监听或进程启动成功当作集群可用。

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

当前对称分区通过停用四条有向隧道实现。新增 netem 结果补充了内核 TCP 故障，但不代表物理 NIC、WAN 或未来原生安全传输的性能。跨 VM ENOSPC/只读/EIO 的已实现范围见下节；2 万/10 万条大状态快照追赶见 [大状态基线](vm-large-state.md)，50 万与长跑入口见 [长跑手册](scale-soak.md)，完整规模与物理宿主断电验收仍待执行。

### 使用与结果

已有三个专用客体和经可信 PVE 通道核对的 SSH 主机密钥后，准备私有 inventory：`ssh_config` 指向管理 SSH 配置；`nodes` 按 node_id 1/2/3 排序，每项包含 vmid、host（IP）和 data_uuid。inventory 同目录还需有经可信通道核对的 `known_hosts`，同时覆盖管理端口 22 和实验端口 2222。每个客体需有匹配的 `/etc/klog-lab.json` 和挂载到 `/var/lib/klog-lab` 的独立 ext4 卷。入口不创建 VM、不格式化磁盘，也不自动接受未知 SSH 主机密钥。

```bash
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 cargo test --offline --manifest-path src/Cargo.toml -p klog -p klog_daemon --no-run
uv run --no-project --offline python src/kernel/klog_daemon/tools/prepare_vm_drills.py --inventory src/target/klog-lab/lab-104-106/inventory.json --daemon-bin src/target/debug/klog_daemon
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_vm_drills.py --inventory src/target/klog-lab/lab-104-106/inventory.json
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_vm_drills.py --inventory src/target/klog-lab/lab-104-106/inventory.json --scenario cross-vm-network
```

服务或构建环境变化后，先以与验证入口相同的 package 选择构建，再重新 prepare；本机编译不会自动部署到 VM。测试会记录每个已检查节点的本机/部署 SHA-256 并拒绝不一致的构建，外层 `validation_issues` 和终端显示具体原因。`--preflight-only` 只检查客体及资源前提，不包含二进制版本校验。

准备入口为专用客体配置有限转发的 sshd、每个方向独立的 SSH service 及二进制，安装步骤通过客体 sudo；daemon、隧道客户端与负载以普通用户运行，专用 sshd 由系统托管。运行入口复用 `run_validation.py` 的构建/发现/结果判定，单例最多 900 秒、构建 120 秒、外层总上限 1050 秒。`cross-vm-recovery` 与 `cross-vm-network` 标记 manual/ignored，常规 `all` 不运行；没有 `KLOG_VM_INVENTORY` 时显式选择会返回 not_run。正式留证使用外层入口，以获得远端清理兜底。

每轮用随机 run ID 创建全新目录，并原子取得每个客体的 `active-run` 目录锁；已有锁时拒绝接管。正常/错误退出先撤销本轮 netem，再停用本轮 daemon 与主动隧道，保留数据目录；外层在超时/中断后再次按 owner 校验清理，不能停其他 run 的服务。连接不可达、owner 不符或清理失败均报告失败并保留证据，不算通过。硬杀外层入口或管理网络长期中断仍可能留下运行中的远端服务，需要持有相同 run ID 的管理员核对后清理；不自动删除数据或未知归属锁。

客户端日志同步保存请求 ID、完整内容、开始/结束时间及 intent/acknowledged/unconfirmed 分类；未知结果只用原 ID 重试。报告保留阶段、退出信号、boot ID、全量比对条数、远端目录、daemon/隧道日志及清理结果。成功后本地临时 klog 私钥由统一入口清理，远端实验数据与凭据保留供复查，目录不可公开上传。专用 SSH 配置、管理及 peer 密钥保存在私有 lab 目录；清理 Cargo target 前需保存实验配置，或通过 PVE 与原管理账号重新配置。

完整 BuckyOS 多 OOD 仍需系统身份/配置供应、托管和消费者接入，`multi-ood` 在统一清单中保持 planned/not_run；独立 daemon 的跨 VM 成功不能代替系统或物理故障域验收。

## 跨 VM：只读、EIO 与扩展 ENOSPC

新增场景仍通过 `tools/run_vm_drills.py --inventory ... --scenario <id>` 执行，全部 manual/ignored。每例使用新的三 voter 集群、临时身份与归属锁，不与网络演练并行。运行前安排维护窗口，记录并临时暂停专用客体的 `apt-daily.timer` / `apt-daily-upgrade.timer`；等待已经运行的升级正常结束，不强杀 apt/dpkg。入口检查两个更新 service 都为 inactive，否则返回未执行；运行结束按原状态恢复 timer。前置只读检查本身不能阻止检查之后新触发的更新，因此需维护窗口配合。场景矩阵：

| 场景 ID | 位置 / 时机 | 必须证明的行为 |
| --- | --- | --- |
| `vm-readonly-raft-follower`、`vm-readonly-raft-leader` | 停止原 Follower/Leader 后把 WAL 镜像 remount 为只读，再启动 | 实际 EROFS，启动非零退出、没有 readiness；原多数派继续写；改回 rw 后原身份恢复 |
| `vm-eio-raft-follower`、`vm-eio-raft-leader` | 正在运行的 Follower/Leader 的 WAL 底层映射切为 dm-error | O_DIRECT 探针取得实际 EIO，daemon 存储错误、Raft Fatal 与非零退出；多数派继续写；修复后完整历史与幂等一致 |
| `vm-enospc-raft-follower`、`vm-enospc-raft-leader` | 仅 WAL 目录所在镜像写满 | 有界 filler 取得 ENOSPC；WAL 错误传播到 Fatal；原数据恢复 |
| `vm-enospc-state-follower`、`vm-enospc-state-leader` | 仅状态库根目录所在镜像写满 | 状态应用的真实存储错误、Fatal、多数派与原身份恢复 |
| `vm-enospc-snapshot-build` | Leader 已发布归档所在目录写满后触发新的快照 | 明确空间错误、原归档内容摘要和 CURRENT_STATE 不变，修复后完整数据可用 |
| `vm-enospc-snapshot-receive` | Follower 落后到日志已被 purge，快照接收目录写满 | 实际 install-snapshot 路径、空间错误，旧归档/generation 不变，修复后安装更新快照并追平 |
| `vm-enospc-snapshot-install` | 同上，但写满状态库/generation 目标卷，归档接收卷保持正常 | 安装路径的空间检查拒绝、旧 generation 不切换且 purge 不越过持久状态，修复后真正安装更新快照 |

只读测试刻意在停止 daemon 后 remount。实测 Linux 对仍持有写句柄的 ext4 直接 remount-ro 返回 EBUSY，所以不将这两个场景描述为运行中自发切只读；运行时写失败由独立 EIO 场景覆盖。快照场景的 filler 必须观察到 ENOSPC，服务本身可以在空间预检时报告 `Insufficient snapshot space`，不要求绕过保护再制造写坏。预留成功后被其他进程再次占满的竞争窗口不在这组矩阵中。

`vm_storage_fault.py` 只在本轮目录里创建固定 128 MiB 普通镜像，每个客体一个，使用专属 loop 和带 run/node UUID 的 device-mapper linear 映射。在私有 mount namespace 中格式化新镜像、复制已停止目标目录、同步文件系统并 bind 到原路径；其他目录仍在健康的数据卷。准备三个客体后再选择当前 Leader/Follower，避免为了布置磁盘而把原 Leader 换成 Follower。只有 namespace/设备准备使用 root；daemon 经 nsenter/setpriv 后 UID 必须非零，并与 holder 的 namespace 相同。

镜像挂载与数据目录设备号、ext4、卷 UUID、loop backing file、dm UUID/table、holder PID 启动时钟及 namespace 都参与校验。拒绝已有状态、符号链接/非规范路径、非固定镜像大小和未知映射；内部 holder 不允许重新格式化历史镜像。工具必须预先存在，至少留有 512 MiB 数据卷空间；前置检查在启动集群/注入前执行，缺少条件返回未执行。

每例先在所有节点写入并核对 24 条基线日志。故障后多数派至少再确认 8 条，结果未知的请求用原 request ID/内容重试。最终分页逐项比较所有副本的全部确认 ID/内容、原身份和第一条请求的去重结果。快照安装场景额外停用待测 Follower 的 peer 隧道、写 64 条，并以真实 purge 位置证明必须走快照；恢复后必须观察到新的 snapshot 位置。

EIO 使用 `suspend --noflush --nolockfs` / reload error / resume，仅针对本轮映射；实际 direct-write 探针不写任意裸设备。修复先停 daemon，再切回 linear、卸载、对该映射运行 `e2fsck -p`，只接受退出 0/1，重挂后重新启动原目录。需要进一步人工修复时失败保留现场，不自动更换身份或 bootstrap。只读改回 rw、ENOSPC 删除本轮 filler 后同步，也由夹具显式重启。

holder 由独立 systemd unit 托管，600 秒到期停止本轮 daemon 并尝试卸载和释放映射；这是实验清理上限，不是生产自愈机制。正常结束、失败和外层 finally 都先按归属清理存储，再停止 peer 服务、释放 owner。dm remove/umount/loop detach 失败、holder 归属变化或无法证明清理完成均不能通过；不使用 lazy/force 卸载掩盖占用。进程中途退出但 loop/dm 已建立的情况，通过镜像 backing file 与 dm UUID 重新确认后清理。

成功与失败均保留镜像，原 `data/` 下被覆盖的目录是复制前基线，运行后对应目标数据在 `storage/volume.img` 内；不能把卸载后的基线目录当成已追平副本重新启动。现场包含 `storage-state.json` 的挂载/注入/修复/清理证明、内核日志、daemon 日志和客户端完整历史。需要检查镜像时先确认无 loop/dm/存活 holder；入口不会自动接管旧 run 或重格式化旧镜像。

generation 安装 ENOSPC 演练暴露并回归了安装与日志 purge 的并发顺序缺陷。持久化屏障保证安装失败后仍可从旧状态启动；本地回归同时覆盖等待安装、失败保留日志、重启加载、取消等待方和状态已提交但尚未 purge 的窗口，见 [流式快照与恢复](snapshot-streaming.md)。

这些场景验证独立 daemon，不表示系统 supervisor 已接入。网络故障后的 Raft 收敛可自动发生；释放空间、修复 EIO/只读卷以及必要的重启仍是明确的外部运维动作。

## 跨 VM：大状态快照追赶与连续恢复

`vm-large-state-20k` 与 `vm-large-state-100k` 复用本节的专用客体和认证隧道。Follower 隔离期间按所选规模累计 2 万或 10 万条 1 KiB 日志与 1000 个 meta 键，确认 snapshot/purge 已越过旧水位后恢复；同时写入日志和运行 CAS 竞争/删除/重建/ABA 历史。记录三节点 RSS、临时目录、共享预留峰值、追平时间与成功/失败延迟，最后逐副本分页核对全部内容。准入、固定配置、采样限制、结果文件及运行命令见 [大状态快照追赶](vm-large-state.md)。同时判定离线发送重试是否复用已有归档。另有连续离线和安装中断各三轮场景；50 万档及参数化长跑已提供手动入口，完整 50 万和小时级结果待操作者执行，见 [长跑手册](scale-soak.md)。生产 SLO 尚未确立。

## 后续阶段与晋级条件（规划）

以下为后续扩展目标；当前已覆盖的存储位置以以上矩阵为准。三台 VM 共享底层 PVE/存储，先在现有资源内建立可复跑的功能证据，再扩大状态和故障域。

| 顺序 | 配置与资源边界 | 验收与晋级条件 |
| --- | --- | --- |
| 1：继续扩展磁盘错误 | 先 Follower，再 Leader；在数据卷内新建固定大小普通镜像，私有 mount namespace 挂载；128 MiB 起步的 ENOSPC，独立镜像只读 remount，独占 loop 上通过具名 dm-error 注入 EIO；现已完成 WAL 只读启动拒绝、运行时 EIO 与矩阵中的 ENOSPC。不得改系统盘、整块数据盘或其他 run 的映射 | 实际 errno/内核日志、错误传播、readiness/Fatal、故障多数派行为、已确认数据/幂等保持；先修复介质，再由夹具显式重启；无法可靠复原时保留现场，不自动 bootstrap |
| 2：更多存储时机 | WAL、状态库、快照空间检查已有独立场景；本机已补下文六处真实 EIO/预留后空间竞争，继续补 BackupEngine 原生恢复写入、发布后同步和间歇故障；镜像、loop、dm 和命名空间都有归属、容量与超时约束 | 旧 generation/快照仍可读、候选状态不半提交、空间预留释放、进程退出/只读拒绝行为与设计一致；每例通过才进入下一位置 |
| 3：跨 VM 大状态 | 2 万、10 万及连续恢复已有多轮记录，50 万入口已实现待完整运行，每条 1 KiB，另加 meta/CAS/幂等历史；隔离 Follower，持续写至确实 purge 后再恢复，必要时中断 install。每档先计算 live DB、候选 generation、收发归档、WAL、保留现场和安全余量 | 必须有实际快照 install/purge 证据；分页/分批全内容核对；采集各 VM RSS、磁盘峰值、共享临时预算、积压/追平时间和并行业务成功/失败延迟。预算或内存余量不足就停在当前档，不自动扩盘或以 OOM 作为基线 |
| 4：稳定性与独立故障域 | 固定种子/配置多轮复跑后再安排数小时长跑；增加独立物理主机、存储或网络故障域后重跑 | 先建立分布，再定吞吐/P99/恢复 SLO；长期无增长泄漏、无确认数据丢失；同 PVE 的三个 VM 不能给这一层盖章 |

每轮固定记录二进制/源码摘要、节点与磁盘身份、注入位置、实际故障证据、完整客户端历史、恢复方式和清理结果。网络暂时异常可由 Raft 自动收敛；存储空间、只读和 EIO 的修复通常需要外部运维动作，测试脚本自动执行这些动作不等于生产系统已支持无人值守恢复。

## 本机：预留成功后的中途错误与状态 SST EIO

`storage-midflight` 是确定性状态机回归，普通 `unit-library` 已覆盖；显式场景用于单独留证，不在 `--suite all` 重复执行。全部故障开关仅在 Rust `cfg(test)` 构建中存在，按每个 `SnapshotResources` 隔离，不提供生产配置或环境变量注入接口。

```bash
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --scenario storage-midflight
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py --fault eio
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py --fault eio --run
```

前两类证据分别计数，不能把模拟 EIO 记成真实介质 EIO：

| 路径 | 已执行组合 | 判定 |
| --- | --- | --- |
| 归档及外层快照发布 | Checkpoint/BackupEngine × archive-write/archive-sync/publish-write/publish-sync × ENOSPC/EIO，共 16 组 | 已预留空间且实际写入至少 64 字节后失败，或写入后同步失败；上一份快照内容不变、最新业务状态保留、临时预算归还 |
| 接收 | receive-write/receive-sync × ENOSPC/EIO，共 4 组 | 部分接收错误释放预算，旧状态不变，可重新接收并安装 |
| 暂存、解包、候选代同步及指针同步 | 两种模式 × stage-write/stage-sync/extract-write/extract-sync/generation-sync/pointer-sync × ENOSPC/EIO，共 24 组 | CURRENT_STATE 和旧快照不变，applied/membership/日志/meta revision 保持一致；错误唤醒并拒绝等待中的 purge，未删除待应用日志；重开后重试、幂等及旧 CAS 拒绝正确 |
| 指针或快照已发布后的目录同步 | Checkpoint × pointer-dir-sync/publish-dir-sync × ENOSPC/EIO，共 4 组 | 返回错误且拒绝 purge；保留候选发布结果和恢复所需 generation。子进程退出后重开得到完整新状态，旧日志仍在，恢复后才允许 purge |

`MIDFLIGHT` 输出记录阶段、errno、失败前完成字节和命中时预留字节；未命中阶段直接失败。写入错误从成功的部分写入继续触发，同步错误发生在目标文件已写入后。接收错误发生在调用 install 之前，不声称这一步已改变 Raft Fatal；安装/构建错误验证的是状态机错误与 purge 屏障。目录同步错误的子进程退出不等于存储断电，也不证明设备缓存已经丢失。

`--fault eio --run` 复用隔离入口，普通用户创建新的 128 MiB 普通镜像；特权 worker 必须进入私有 mount/PID/network namespace，仅为该镜像建立带随机 UUID 的 loop/dm linear 映射。状态库在镜像盘，Raft 日志和外层快照在健康盘。控制器先打开状态库 SST 的 O_DIRECT 读句柄，切到 error target 后要求实际 errno=5；测试随后构建快照，要求存储错误、purge 不越过原持久位置、健康盘上的待应用日志仍在。此次本机实测错误落在 checkpoint 临时 MANIFEST 的 fdatasync，补上 Raft WAL 以外的真实错误证据。

测试关闭数据库句柄后由控制器恢复 linear、正常卸载、对本轮映射运行 `e2fsck -p`（仅接受 0/1）并重挂。重新打开原状态后核对所有已确认日志、meta revision、applied，再重放保留日志并检查重复 request ID 和陈旧 CAS；最后再次重开核验。这里是存储层验证，不包含三节点 quorum、daemon readiness/Fatal 或自动 supervisor 恢复。

每步检查 backing file、dm UUID 和完整映射表，只接受严格递增的 inject/repair 控制请求，不允许请求指定设备或命令。SIGTERM 由 runner 回收自己创建的进程组并记录中断，worker 再清理本轮设备；不按 UID 扫描或终止进程。正常卸载、dm remove、loop detach 任一步失败都不能通过，失败镜像保留；SIGKILL/宿主崩溃仍可能留下设备，须根据 `device.json` 和实际 backing file/UUID 人工核对后清理，不用 force/lazy 掩盖占用。

后续已补下节六个位置的真实 EIO 和空间竞争入口；间歇 EIO、发布后目录同步及 BackupEngine 特有恢复路径的逐位置真实故障仍需独立扩展，原确定性矩阵不能代替这些设备层场景。原始记录见 [本机存储验收](../../notepads/klog-storage-midflight-2026-12-30.md)。

## VM 硬停与物理故障域：后续执行准入

本轮没有连接、prepare、重启或硬停三台 VM。等待当前长跑结束并独占实验室后，按以下顺序执行；未建立执行器和实际证据前保持 planned/not_run：

1. **专用 Follower 硬停**：核对 VMID/name、run owner、节点 DID、磁盘 UUID、二进制摘要和原 boot ID，排空旧演练映射。由故障域外控制端保存客户端 intent/ACK/unknown，再停止客体进程；多数派持续写。启动同一 VM、同一磁盘，记录新 boot ID、原身份、实际 snapshot/purge 追赶和全部已确认历史。
2. **专用 Leader 硬停**：复用上述准入，必须先观察当前 Leader，再注入并记录新 Leader。保存所有在途未知结果，以相同幂等键查询/重试，不能把超时算作未提交；核对全日志和 meta/CAS 历史后才开始下一例。
3. **两台专用 VM 不可用**：单独独占运行，验证剩余单节点不能成功确认缺少 quorum 的新写入；恢复原节点后核对全部 ACK 与未知结果，禁止自动重新 bootstrap 或创建替代身份。记录恢复时间、内存/临时空间峰值及清理结果。
4. **三个物理宿主**：先完成宿主、存储、电源、交换机和控制端的故障域清单，一台 voter 对应一个独立宿主及本地盘。授权针对专用宿主/供电控制逐例安排；同一 PVE 的三个客体、同宿主嵌套 VM、两个宿主的 2+1 分布都不能证明任意单物理宿主失效仍有多数派。

VM 硬停需要针对专用 VM 的 PVE 读状态/停止/启动权限；不需要借此扩大为宿主重启、共享桥或共享存储修改。恢复通路、外部超时 watchdog 和历史落盘应先完成，再接入硬停动作。客体硬停仅证明该虚拟故障边界，不能记为控制器缓存丢失、真实硬盘断电或独立物理域通过。

## 本机：六个位置的真实 EIO 与空间竞争

```bash
CARGO_INCREMENTAL=0 CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 cargo test --offline --manifest-path src/Cargo.toml -p klog -p klog_daemon --no-run
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py --fault eio --location archive --run
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py --fault enospc-race --location generation --run
```

`--location` 可选 archive、publish、receive、stage、extract、generation；原 `--fault eio --location state` 保留状态 SST 场景，普通 `--fault enospc` 保留多数派写满场景。每次创建独立 128 MiB 镜像，复用 namespace、镜像路径、dm UUID、映射表、控制序号与清理检查。先构建再进入隔离 net namespace；worker 使用 `CARGO_INCREMENTAL=0`，避免依赖宿主增量缓存状态。

| 位置 | EIO 注入时机 | 外部空间竞争时机 |
| --- | --- | --- |
| archive | Checkpoint 归档写完、归档 fsync 前 | 至少写入 64 字节后 |
| publish | 外层快照文件写完、fsync 前 | 外层文件至少写入 64 字节后 |
| receive | 实际接收完成、接收文件 fsync 前 | 接收至少 64 字节后 |
| stage | 安装暂存文件复制完成、fsync 前 | 暂存复制至少 64 字节后 |
| extract | 原生快照文件解包完成、文件 fsync 前 | 解包至少写入 64 字节后 |
| generation | 候选代校验与关闭完成、整代同步前 | 候选代完整同步、即将新建 CURRENT_STATE 临时指针前 |

测试实例使用 `cfg(test)` 的阶段暂停回调，记录已完成字节及非零预留；回调不返回伪造的 errno。控制器核对阶段及执行 PID，再切到 dm-error，要求镜像内 O_DIRECT 探针返回 errno 5；klog 实际操作也必须返回 EIO。空间竞争由另一个进程对镜像内普通文件分块 posix_fallocate，直到真实 ENOSPC 且可用空间不超过一块，保存竞争前后余量、分配字节和 PID；klog 自身也必须遇到 ENOSPC，仅竞争进程报错不算命中。

generation 竞争专门放在新建指针前：指针写完以后再填满剩余空间，已有文件分配仍可能让同步成功，这种轮次不能作为 ENOSPC 命中。新位置的完成字节来自已落盘候选代，预留仍有效；故障发生在正式指针发布之前。

每例检查失败未越过 purge 水位、健康盘待应用日志保留；关闭库后由控制器恢复映射/删除竞争文件、卸载、fsck、重新挂载，再打开旧指针并核对 applied/membership、全部日志字段与 meta revision。随后重试安装、检查幂等原 ID 和陈旧 CAS 拒绝、验证 purge 可继续以及无多余 generation/临时工作目录。介质失败时删除也可能失败，保留的预留按现有重开清理语义处理，不把故障中的无法清理误判为已释放。

当前实际数据路径使用 Checkpoint。共享文件路径的真实错误、模拟矩阵中的 BackupEngine 与生产断电是不同证据；后续仍需 BackupEngine restore 原生写入、指针/快照已发布后的目录同步、间歇故障及跨 VM 故障交叉。测试脚本的 fsck/重新挂载和重开是显式运维动作，不表示生产自动介质修复。

## 对应实现

- `src/kernel/klog/src/snapshot_io/faults.rs`
- `src/kernel/klog/src/test/state_machine_safety/{storage_midflight,storage_device}.rs`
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

- `src/kernel/klog_daemon/tools/vm_storage_fault.py`
- `src/kernel/klog_daemon/tools/tests/test_vm_storage_fault.py`
- `src/kernel/klog_daemon/tests/cross_vm/storage.rs`
