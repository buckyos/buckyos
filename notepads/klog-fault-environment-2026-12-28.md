# klog 故障演练环境盘点与实施记录

## 提交与本轮范围

上一批流式快照、原子恢复和空间预算已提交为 `79d740af4 Stream klog snapshots with atomic generation recovery and shared budgets`，位于 `/home/bucky/work/buckyos-klog` 的 `feature/klog`。未推送、未提 PR。

本批新增隔离 ENOSPC 入口、真实三节点回归、入口保护性测试和演练方案，按用户确认提交到本地 feature/klog，提交标题为 Add isolated klog disk fault drills and execution guards。本轮未修改 klog 生产逻辑、持久格式、协议、共享类型或第三方依赖；使用 Python 标准库、现有依赖和测试夹具。

## 当前环境：现场只读核对

| 位置 | 实测情况 | 能承担的范围 |
| --- | --- | --- |
| 开发机 `bucky-dev` / `192.168.1.174` / VM 100 | Linux，48 GiB 配置内存、约 24 GiB 可用；工作目录独立 ext4 数据盘约 1.7 TiB 可用；普通用户及非交互 sudo；namespace/loop/ext4 工具齐全 | 已实际通过私有 mount/network/PID namespace 和 128 MiB ext4 ENOSPC |
| PVE `192.168.1.56` / `luren-pve` | PVE 9.2.2；单一在线 PVE 节点；现场约 47.4 GiB 可用 RAM；`local-lvm` 可用约 2.15 TiB，thin data 使用 38.32%、metadata 3.11%；vmbr0 UP、NTP synchronized | 有资源新增小型专用 VM；尚未创建，不能声明跨 VM 演练已运行 |
| VM 102 / `192.168.1.204` | 8 GiB 配置内存、约 6.7 GiB 可用；根盘约 155 GiB 空闲；`buckyos.service`、gateway/system-config/verify-hub 和应用正在运行，`/opt/buckyos` 在根盘 | 保留现有系统，不作为断网、填根盘、关机故障目标 |
| VM 101 / `usdb-test`；VM 103 / `buckyos-win11` | 已有运行中的其他工作负载 | 不复用、不改动 |

PVE 已配置 VM RAM 总和为 112 GiB，实际主机内存约 125.7 GiB。可用值会变，创建前重新核对容量、VMID 和工作负载。`/tmp` 是内存文件系统，盘点时仅约 3.3 GiB 空余，因此本轮镜像和主要现场均保存在工作数据盘。

SSH 核对使用 `-F /dev/null -o BatchMode=yes -o StrictHostKeyChecking=yes`；未读取或输出私钥，未修改远端配置或服务。PVE 上已有镜像 `/var/lib/vz/template/iso/ubuntu-26.04-provision-20261027/ubuntu-26.04-server-cloudimg-amd64.img`（约 820 MiB）及摘要文件；此次仅确认存在，创建前仍须校验内容摘要和镜像启动状态。

## 可审批的专用 VM 资源方案

| 拟用 VMID | 名称 | vCPU / RAM | 系统盘 / 可丢弃数据盘 |
| --- | --- | --- | --- |
| 104 | klog-lab-1 | 2 / 2 GiB | 16 / 8 GiB |
| 105 | klog-lab-2 | 2 / 2 GiB | 16 / 8 GiB |
| 106 | klog-lab-3 | 2 / 2 GiB | 16 / 8 GiB |

盘点时 nextid=104；真正创建时必须重新检查三个 ID 都未占用。合计新增 6 vCPU、6 GiB 配置内存、72 GiB 虚拟磁盘，RAM 配置总和变成 118 GiB，给宿主保留约 7.7 GiB 名义余量。thin provision 不等于预留了物理容量；每次演练前检查存储池余量与 metadata。该配置用于功能/故障验证，不作为独占 CPU 的性能基线。

拟使用已有 Ubuntu cloud image、cloud-init、普通测试账号和专用 SSH 凭据；不复制现役节点的身份/数据/私钥。实验 VM 的长期创建、磁盘分配和凭据供应尚待确认，本轮没有执行 `qm create` 或修改任何已有 VM。批准后先校验镜像，创建并验证客体启动、时钟、管理 SSH、数据盘归属，再准备隧道和三 voter 配置。每例结束清理实验进程与隧道，失败保留状态；删除 VM/数据盘另行明确生命周期，不在故障脚本中自动删除。

具体隧道拓扑、验收顺序与故障作用域见 [故障演练设计](../design/klog/fault-drills.md)。实验服务保留 loopback，通过校验主机密钥的 SSH 隧道覆盖 Raft/inter-node/admin 链路；管理 SSH 与实验故障通路隔离。跨机编排尚未实现，清单的 `multi-ood` 保持 planned/not_run。

这一组 VM 共用一台物理 PVE 和底层存储，只能验证跨 VM、客体重启与虚拟数据卷故障。物理宿主失效、独立存储介质和断电验收需要再提供独立物理故障域；完整多 OOD 还需系统身份/配置、托管和消费者接入。

## 实际验证与现场

- 最终真实盘满：`src/target/klog-validation/storage-enospc-final/result.json`。固定镜像 134217728 字节；实际 ext4 总容量 108974080 字节；填写 filler 直至真实 errno 28，Follower 因 Raft Fatal 退出码 1；健康多数派在其退出后继续确认 8 条新写，最终运行恢复后所有副本逐项核对全部 13 条确认日志、身份和 readiness，并验证集群幂等重试。故障出现前在途复制的时序会影响最终条数，验收检查每轮全部确认内容而非固定条数。
- 最终 runner 回归：`src/target/klog-validation/storage-runner-final/result.json`，21 个 Python 测试，含 6 个隔离入口保护性测试。覆盖 root/工具/空间前提拒绝、namespace timeout、部分隔离、退出码不一致、卸载/loop 检查失败、缺失/损坏报告、失败镜像保留和成功清理。
- 缺少隔离盘：`src/target/klog-validation/storage-no-volume/result.json`，明确 `not_run`，0 passed / 0 failed / 1 not_run。直接 Cargo 的用例为 ignored，日志 `/tmp/klog-storage-ignored.log`，不把它计为成功执行。
- `cargo fmt --check`、`git diff --check` 和 `cargo clippy -p klog -p klog_daemon --all-targets --offline` 通过，已有依赖/公共夹具告警保留；Clippy 日志 `/tmp/klog-storage-clippy.log`。
- 首次运行 `enospc-isolated-first` 已真实触发 ENOSPC，但测试把身份文件采样放在初始化标志稳定之前，导致身份比较失败。调整为初始化追平后、故障注入前采样，后续实际运行通过；首次失败镜像和日志仍保留，没有以重跑覆盖失败现场。该修正只涉及测试夹具。

最终专项必须同时满足测试通过、卸载完成、loop 已释放，成功镜像才删除。最终已确认无测试 daemon 遗留、没有 loop 关联、产物均归普通用户所有，最终报告的源码摘要与当前源码一致。以最终报告和命令日志中的实际计数为准；测试源码摘要记录在内层 `validation/result.json`，不以文档描述代替执行结果。

本轮未重跑完整 workspace、`buckyos-build.py` 或在线 Zone DV；没有跨 VM/物理机、EIO、只读盘、Leader/状态库/快照 ENOSPC、硬断电及长期容量验收。上一批全量回归与资源基线证据仍见快照实施记录。

检查了 `doc/zh_CN/architecture-layers.md`、`kernel-storage.md`、`reuse-for-services.md` 及 SDK/cmd_skills 引用：对外文档仅说明 klog 未接入/不随系统安装，仍与当前一致；没有 klog 操作手册或 SDK 接入需要改动。本轮更新模块 readme/TODO、内部恢复/验证设计并新增故障演练设计。
