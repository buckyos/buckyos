# klog 跨 VM 网络故障与后续测试计划

本轮继续在 `feature/klog`、`/home/bucky/work/buckyos-klog` 开发，保留上一轮三 VM 演练代码；本轮不提交、不推送、不创建 PR。基础部署和上一轮恢复证据见 [跨 VM 记录](klog-cross-vm-drills-2026-12-29.md)。

## 范围与入口

复用 VM 104/105/106：每台 2 vCPU、2 GiB RAM、16 GiB 系统盘、8 GiB 独立 ext4 数据卷。实际重新核对客体身份、卷 UUID、NTP/时钟、空闲状态和部署二进制。所有操作限定在专用测试 VM，未操作 PVE 网桥或现有 BuckyOS VM。

新增 `cross-vm-network`，默认 `cross-vm-recovery` 保持原行为。两个 manual/ignored 场景共用 Rust target，清单 `case` 选择精确的不同用例，并与用户筛选求交；空筛选不能通过。

- `tools/vm_network_fault.py`：只用标准库与客体已有 tc/ip/systemd，在 lo 上按 Raft 转发端口施加故障；校验客体、run、端口和原 qdisc；先挂 120 秒 watchdog 再注入，清理只接受本轮归属。
- `tests/cross_vm/network.rs`：非对称黑洞、30±5 ms 延迟、10% 随机丢包、独立 watchdog 到期撤销；用真实 TCP 探测、内核计数和完整内容证明故障与恢复，不能仅根据 tc 命令成功判定。
- `run_vm_drills.py` / `cross_vm.rs`：正常及异常清理先撤销 netem，再停服务和释放 owner；撤销失败保留归属，外层继续清理其余客体。
- 回归新增作用范围、错误身份/归属、非默认 qdisc 拒绝、部分注入失败、watchdog 先于故障、清理失败保留状态、场景选择与空交集。

注入位置是 SSH 加密前的本地 Raft TCP 转发段。黑洞针对一个节点主动连接 peer 的 dst_port，反方向独立连接仍通；延迟/丢包匹配选定连接的 src/dst 端口。它覆盖真实内核 TCP 行为，但不覆盖物理 NIC/WAN 的单向 IP 故障。管理 SSH 22、实验 SSH 2222、admin/rpc 不匹配规则，eth0 qdisc 前后保持一致。

## 实际验证

主报告保存在 `src/target/klog-validation/`：

| 产物目录 | 实际结果 |
| --- | --- |
| `vm-network-first` | 初轮三种注入通过，48 条确认日志全副本一致；延迟探测中位数 0.596→121.622 ms，随机丢包计数 82 |
| `vm-network-watchdog` | 完整网络场景通过，外层耗时 155.292 秒；黑洞 30 个丢包，反向连接成功；延迟探测中位数 0.452→120.419 ms，97 个包经过 netem；随机丢包计数 58、通过 506 个包；额外黑洞由客体 watchdog 在约 122.081 秒撤销 |
| `vm-recovery-network-regression` | 原恢复场景复跑通过，39.350 秒；Follower/Leader SIGKILL、Leader VM 重启、对称隧道分区，57 条确认日志全副本一致 |
| `vm-network-runner` | 统一入口执行 35 项 Python 回归，通过且无 skipped |
| `vm-network-missing-inventory` | 显式选网络场景但没有清单，退出 2，0 passed / 0 failed / 1 not_run；没有执行客体故障 |

上述毫秒数是故障是否生效的 TCP 建连加 HTTP 响应探测，秒数含控制/清理成本，均不作为业务延迟或生产恢复 SLO。随机丢包有限样本不要求精确等于 10%，记录实际 seed、packets、drops 和探测失败。

网络场景初始写 24 条，三个故障期间各确认 8 条；所有副本逐项比对全部 48 条 ID/内容，最终第一条 request ID 的去重结果不变。所有 daemon PID、VM boot ID、持久身份未变。watchdog 实测没有发送 clear，也没有重启 VM/daemon；恢复后连接、readiness 和全部内容重新验证成功。它证明客体 systemd 可独立撤销，不代表硬杀控制器后的所有远端服务都自动关闭。

已测试的 `cross_vm.rs`、`network.rs`、`vm_network_fault.py`、`run_vm_drills.py`、`run_validation.py` 当前 SHA-256 均与完整网络报告一致，核对保存在 `vm-network-watchdog/network-summary.json`；之后只完善清单断言文案和文档，新增 Python 回归由独立入口执行。部署二进制摘要仍为 `bfa40d20caf16679954305df41800474302ae477c7c6bf37b6309eda925e3460`，三节点运行前逐台核对。

`cargo fmt --check`、`git diff --check`、`cargo clippy -p klog -p klog_daemon --all-targets --offline` 通过；依赖和既有公共夹具告警保留，日志 `/tmp/klog-network-clippy.log`。没有执行完整 workspace 测试、全量 BuckyOS 构建或系统 Zone DV。

三台最后状态记录在 `src/target/klog-lab/lab-104-106/network-final-guests.json`：没有 active-run、netem 状态或活跃故障 timer；lo 回到 noqueue；本轮 daemon 与主动隧道 inactive/disabled；实验 sshd 保留，数据与历史现场保留。失败/测试凭据目录仍不可公开上传。

## 下一步及环境条件

详细实施顺序和验收条件已写入 [故障演练](../design/klog/fault-drills.md) 的“后续阶段与晋级条件”：

1. 在数据卷的新建有界镜像中做跨 VM Follower、再 Leader 的只读/EIO/ENOSPC，记录真实 errno、健康状态、多数派写入和修复后的完整数据；先具备 loop/dm/mount 归属与可靠清理，再注入。
2. 按 WAL、状态库、snapshot build/install 拆分存储错误，分别证明错误传播、generation 原子性和空间预留释放。
3. 2 万→10 万→50 万条跨 VM purge 后快照追赶，增加 meta/CAS 历史、进程 RSS/空间、并行写延迟、预算峰值与 install 中断证据；每档先通过资源准入再升级规模。
4. 稳定多轮后做长跑，再扩展独立物理故障域与系统多 OOD 验收。

本轮只读检查发现三台都已有 dmsetup、losetup、mkfs.ext4、mount/umount、unshare；内核提供 linear/error targets；数据卷各约 7.35 GiB 可用。证据 `lab-104-106/storage-next-preflight.json`。这满足下一阶段的基础工具/空间条件，但尚未创建或切换 dm 映射，不能算已通过 EIO/只读演练。未新增依赖、工具包或扩大 VM 配置。

三台仍共享同一 PVE/底层存储；大状态 50 万档能否满足 2 GiB RAM 和临时空间预算，要由前两档测量决定。网络可自动收敛；磁盘修复和永久丢失 quorum 的处置仍需外部运维，不能自动重新 bootstrap。

## 联动范围

本轮只改实验工具、测试与内部设计/记录，不改 daemon 产品行为、kRPC/SDK、持久格式、共享类型、第三方依赖、构建安装清单或 scheduler。已检索 `doc/zh_CN`、`sdk/zh_CN` 与 `buckyos_admin`：对外文档的 klog 未接入/不随系统发布/system-config 直接依赖 etcd 的描述仍成立；没有需要调整的用户 CLI、系统手册或翻译。
