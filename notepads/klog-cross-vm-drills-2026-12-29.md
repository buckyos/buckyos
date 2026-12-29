# klog 专用 VM 创建与跨 VM 故障演练

## 提交与权限

按用户确认，上一批隔离 ENOSPC 与测试入口已提交到 `feature/klog`：`2cbd96a6f Add isolated klog disk fault drills and execution guards`。没有推送或创建 PR。本轮跨 VM 入口、回归和文档保持未提交。

创建需要 PVE 虚拟机创建、磁盘分配及客体网络配置权限。本机已有经主机密钥验证的 `root@192.168.1.56` SSH，现场 `id` 确认 uid=0；无需用户再提供密码或授权账号。操作仅使用已批准的 VM 104–106、对应新磁盘及实验账号；没有修改 PVE 网桥或 VM 100–103。最终回查原有四台 VM 仍在运行。

## 已创建的环境

| VMID | 名称 | 当前 DHCP 地址 | vCPU / RAM | 系统盘 / 数据盘 |
| --- | --- | --- | --- | --- |
| 104 | klog-lab-1 | 192.168.1.125 | 2 / 2 GiB | 16 / 8 GiB |
| 105 | klog-lab-2 | 192.168.1.178 | 2 / 2 GiB | 16 / 8 GiB |
| 106 | klog-lab-3 | 192.168.1.150 | 2 / 2 GiB | 16 / 8 GiB |

PVE 为 `luren-pve`，三台都在 `local-lvm`，使用独立 VirtIO SCSI 数据盘、固定 2 GiB 内存（balloon=0）、现有 vmbr0 和 DHCP。总计新增 6 vCPU、6 GiB 配置内存、72 GiB 虚拟磁盘；thin provision 不是物理容量预留。当前均运行，设置 onboot=0，PVE 重启后需显式启动实验 VM，避免自动启动故障负载。没有给 DHCP 做静态租约；地址变化后需从 PVE 可信通道核对并更新清单和 known_hosts。

复用 PVE 缓存的 Ubuntu 26.04 cloud image，SHA-256 与缓存的校验记录一致：`5645d0318ad21f643ebb1ac4567514620e9893380b07b0201fda163baa5b7eb5`。这是对已有镜像一致性的核对，不新增上游镜像来源验证声明。

数据盘先检查唯一 serial `klogdata104/105/106`、8 GiB、无分区、无已有文件系统，再格式化 ext4，按 UUID 挂载到 `/var/lib/klog-lab`。三台 UUID 各不相同，目录归普通用户 bucky。客体有 qemu-guest-agent、SSH 和 NTP；三台已实际完成重启后的管理连接和数据盘持久挂载验证：105/106 均在集群故障中重启，104/106 另行正常重启核对。原 VM 102/204 的 BuckyOS 没有参与故障注入。

管理及实验凭据保存在私有目录 `src/target/klog-lab/lab-104-106/`，不纳入 Git。SSH 主机公钥通过已信任的 PVE guest-agent 通道获取并固定；管理访问使用同目录 `ssh_config`，不关闭 StrictHostKeyChecking，也不修改用户全局 SSH 配置。

```bash
ssh -F /home/bucky/work/buckyos-klog/src/target/klog-lab/lab-104-106/ssh_config klog-vm-1
```

## 演练入口与实际覆盖

实现见 [故障演练设计](../design/klog/fault-drills.md)。三个入口/回归主要位置：

- `tools/prepare_vm_drills.py`：核对专用客体标记、磁盘 UUID、时钟、空闲归属，部署相同摘要的 stripped daemon；配置专用 klog-peer 账号、2222 SSH 服务和六条有向转发。管理 SSH 22 不参与分区。
- `tools/run_vm_drills.py`：复用统一验证入口；总限时、失败证据、按本轮 owner 的远端清理兜底。
- `tests/cross_vm.rs`：当前构建与已部署二进制摘要比对、空目录唯一 bootstrap、readiness、完整日志与身份验证、SIGKILL、VM 重启和隧道分区。

这里的路径均相对于 `src/kernel/klog_daemon/`。没有修改生产逻辑、协议、落盘格式、共享 API、SDK、系统安装清单或第三方依赖。`doc/zh_CN/architecture-layers.md`、`kernel-storage.md`、`reuse-for-services.md` 仍准确描述 klog 未接入系统；SDK 与 cmd_skills 没有 klog 实验入口，因此无需联动修改它们。内部验证/恢复/故障设计和 TODO 同步更新。

实际故障顺序：三 voter 形成并全部 ready；三个节点分别发起写入以覆盖转发；Follower SIGKILL 后多数派写入；Leader SIGKILL 后切主写入；新 Leader 所在 VM 重启后切主及原身份恢复；切断 Leader 节点四条入/出向隧道，少数派不 ready、新写得不到确认，多数派继续写；恢复隧道，使用原 ID 收敛未确认请求。

每次故障期间多数派新增 8 条确认日志，最终全部 57 条已确认日志在三个副本上逐项比对 ID/完整内容；再次重试第一条请求，确认 ID 不变。持久身份的 schema、cluster、node、bootstrap、DID 和 stores_ready 保持一致，initialized 允许首次重启从 false 变为 true。原成员关系保持三个 voter，无重建集群或替换身份。

网络恢复后 Raft 自动选主/追平。进程强杀由测试显式重启；客体重启通过本轮临时启用的 systemd unit 拉起原目录。当前不是 BuckyOS 系统托管接入，也不能据此宣称所有存储故障都能无人干预恢复。

## 验证、判定与保留现场

- 最终专项：`src/target/klog-validation/vm-recovery-delivery/`，外层 `result.json`、内层 `validation/result.json`、命令日志中的 `KLOG_VM_RESULT` 共同记录构建摘要、阶段、57 条日志核对及清理结果；最终状态 passed，源码摘要与工作区一致，部署摘要为 `bfa40d20caf16679954305df41800474302ae477c7c6bf37b6309eda925e3460`。
- 前一轮收紧 readiness 后的完整验证：`vm-recovery-ready-final/`，40.853 秒，57 条确认记录全部一致。时间包含本机编译缓存及测试控制成本，只作为执行证据，不是生产恢复 SLO。
- Python 回归 25 项：`vm-runner-final/`。新增的 VM 保护性测试覆盖客体/挂载/身份不符、root、NTP/时钟偏差、已有 owner、重复 VM/不安全地址、前置失败不操作客体、某台清理失败后仍继续清理其余客体。
- 无 VM 清单：`vm-missing-inventory/`，`not_run`（0 passed / 0 failed / 1 not_run），不能当作执行通过。正常 all/Cargo 不自动执行 manual/ignored 跨 VM 用例。
- `cargo fmt --check`、`git diff --check`、`cargo clippy -p klog -p klog_daemon --all-targets --offline` 通过，已有依赖/公共夹具告警保留；最终日志 `/tmp/klog-vm-clippy-delivery.log`。
- PVE 回读、三台 guest 最终核验和部署摘要分别在 lab 目录的 `final-pve-inventory.json`、`final-guest-verification.json`、`prepared.json`；额外正常重启证据保存在 `guest-reboot-verification.json`。成功与失败 run 的远端数据保留在 `/var/lib/klog-lab/runs/`，不自动覆盖或删除。

初次准备时，脚本使用 lsblk 的短设备名，格式化步骤因没有绝对路径而失败；cloud-init 的 runcmd 后续命令成功掩盖了前一步失败。通过缺失实验标记识别，改用完整设备路径后在相同空盘上完成准备，没有格式化系统盘。三台最终以实际挂载、UUID、普通用户访问和重启结果验收，不以 cloud-init done 作为充分条件。

首次跨 VM 测试 `vm-recovery-first/` 因身份文件的 initialized 标记合法推进、以及 systemd 创建的 root 日志文件不可由普通用户读取而失败；改为严格比较稳定身份字段并验证初始化完成，启动前以普通用户预建日志。首次现场保留，补取的原日志在 `recovered-node-*.daemon.log`。后续 `vm-recovery-final/` 发现成员已出现但尚未应用完成，首次业务写被正确拒绝为 `membership_not_applied`；夹具改为等待 readiness，再开始负载，未放宽产品错误判定或修改生产逻辑。

运行后停用本轮 klog 及主动转发、释放归属锁，保留 VM、数据、日志和专用 SSH 服务，便于下一轮复跑。凭据与失败目录不能直接公开上传；Cargo target 清理前应保存实验配置，或经 PVE 与原管理账号重建实验连接。

## 边界与下一步

三台 VM 共用一台 PVE 和同一底层存储，不构成三个物理故障域。现阶段完成的是独立 daemon 的跨 VM 功能故障验证，没有完整多 OOD、独立宿主掉电、介质/控制器故障或系统 Zone DV。

下一步建议在本组专用 VM 上依次补：非对称链路与内核级延迟/丢包；只读/EIO 和更多 ENOSPC 位置；大状态 purge 后快照追赶、共享预算与业务延迟观测。物理宿主故障验收需要额外独立机器；灾备导入仍需一致备份校验与导入工具。本轮未执行完整 workspace 测试、buckyos-build.py、系统 DV、meta 全历史验证或长期容量压测。
