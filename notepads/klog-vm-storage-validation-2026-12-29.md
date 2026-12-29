# klog 跨 VM 隔离存储故障验证

本轮先按用户授权提交上一轮跨 VM/网络演练：`47a0066d6 Add cross-VM recovery and bounded network fault drills`，仍在 `feature/klog`。此后的存储测试、持久化修复和文档改动保留未提交；未推送、未创建 PR。

## 实现范围

复用 VM 104/105/106 的专用数据卷，每个场景每台新建固定 128 MiB 普通镜像，使用私有 mount namespace、独占 loop 和具名 device-mapper。仅将 WAL、状态库根目录或快照目录之一 bind 到隔离卷，其余位置保持健康。运行 daemon 的 UID 仍为普通用户。未更改 PVE 网桥、系统盘、整块数据盘或已有 BuckyOS VM。

`vm_storage_fault.py` 校验客体标记、数据 UUID、run owner、canonical 路径、镜像类型/大小、loop backing、dm UUID/table、holder PID/start ticks/namespace；拒绝接管或重新格式化历史镜像。外层与 holder 都有时间上限；退出后先停 daemon，再撤销映射并确认 loop 释放，失败保留 owner 和现场。镜像保留，不能将 bind 下方的复制前基线误当作最新副本。

矩阵包含 WAL 的 Follower/Leader 只读启动拒绝和运行中 EIO，WAL/状态库的 Follower/Leader ENOSPC，以及 Leader 快照构建、Follower 快照接收和 generation 安装的 ENOSPC。注入必须得到真实 errno；服务须拒绝启动或 Fatal/退出 1，多数派继续确认至少 8 条，修复后原身份重启、readiness、分页全量 ID/内容与幂等重试一致。快照安装场景先写到 Leader 已 purge 越过离线 Follower，再要求实际快照路径与恢复后的新快照位置。

只读在停止 daemon 后 remount，实测运行中写句柄使 remount-ro 返回 EBUSY。快照空间预检可以先于真实归档写入失败；不把本轮描述为预留之后写入/解包中途的空间竞争测试。EIO 通过 dm-error 与 O_DIRECT 探针证明，修复需恢复 linear、卸载、e2fsck -p（只接受 0/1）并重新挂载。

## 实际发现与修复

1. generation 安装 ENOSPC 暴露真实恢复缺陷：OpenRaft 0.9.26 将安装提交后台后立即执行 purge。安装因 `required=16777216, available=20480` 拒绝，旧状态/快照停在 index 34，而日志水位已推进到 98；释放空间后重启触发 purge 高于 snapshot 的断言。证据保存在 `vm-storage-matrix-v3/enospc-snapshot-install`。新增生产 RocksDB 与状态机持久化屏障，成功安装发布前不放行 purge，失败唤醒等待者并保留旧日志/水位；重启从已验证 applied 状态初始化。覆盖并发 purge、失败后重启、等待方取消和状态已提交而尚未 purge 的窗口。不修改落盘/网络格式，不修饰旧失败现场。
2. 来宾 unattended-upgrades 在一轮准备过程中重启 systemd/holder，guard 拒绝重新格式化旧镜像，测试失败且保留现场。`vm-storage-matrix-v2/system-interference.json` 留证。增加更新服务必须 inactive 的前置条件；维护窗口等待已有更新自然结束，临时暂停 apt timers，结束按原状态恢复。没有强杀 apt/dpkg。`vm-storage-maintenance-guard` 实际返回 not_run，未启动故障。
3. 连续用例中控制端固定端口 43002 bind 失败，具体占用者未捕获，不能归因于产品故障或直接声称 TIME_WAIT。改为复用现有空闲端口分配和认证映射，并验证 SSH/监听就绪；首个最终场景刻意占用原六个固定控制端口进行真实回归。
4. 初轮快照构建夹具在写够触发快照前等待换主，造成超时；改为读取当时 Leader 并有界驱动写入。错误日志只检查注入后的字节区间，不能用启动时旧日志证明本轮安装/失败。

## 验证与证据

正式报告均在 `src/target/klog-validation/`，成功/失败现场和历史均保留。部署二进制 SHA-256：`2bb50240df29d9f6d6a5d5652162b618d58eb4be8d0fb7ac9d902217b2a33c71`，三台运行前逐台匹配。

- `storage-purge-local`：156 项通过，包含 klog 库、daemon 单测和 4 项恢复集成回归。
- `storage-runner-snapshot-final`：46 项 Python 测试全部通过；小预算三节点 purge 后快照追赶通过。
- `vm-storage-missing-inventory`：缺少 inventory 返回 not_run，不执行故障。
- `vm-storage-matrix-v4/vm-enospc-snapshot-install`：修复后的真实 generation ENOSPC 已通过；随后只读场景因控制端口冲突在注入前失败。
- 最终矩阵 `vm-storage-matrix-v5`：11 项存储故障及原跨 VM 恢复场景全部通过；33 个存储清理结果均确认 loop 已释放、dm 已撤销。每份正式报告记录的 96 个源码摘要全部与最终源码一致，汇总为 `verified-summary.json`。

| 场景 | 全副本确认日志 | 实际 errno |
| --- | --- | --- |
| `cross-vm-recovery` | 57 | — |
| `vm-eio-raft-follower` | 33 | 5 |
| `vm-eio-raft-leader` | 33 | 5 |
| `vm-enospc-raft-follower` | 38 | 28 |
| `vm-enospc-raft-leader` | 38 | 28 |
| `vm-enospc-snapshot-build` | 38 | 28 |
| `vm-enospc-snapshot-install` | 96 | 28 |
| `vm-enospc-snapshot-receive` | 96 | 28 |
| `vm-enospc-state-follower` | 34 | 28 |
| `vm-enospc-state-leader` | 34 | 28 |
| `vm-readonly-raft-follower` | 32 | 30 |
| `vm-readonly-raft-leader` | 32 | 30 |

网络公共入口回归 `vm-storage-network-final` 通过：非对称黑洞、延迟、丢包、独立 watchdog，48 条确认日志全副本一致。watchdog 实际约 122.096 秒自行撤销，外层总耗时 157.251 秒；源码摘要与最终实现一致。这些时间用于证明执行边界，不作为恢复 SLO。

收尾已重新检查三台：无 active-run、无遗留 loop/dm 或活跃存储/网络故障 unit，lo 恢复 noqueue；daemon 和主动 peer 隧道 inactive/disabled，专用 sshd 保留。控制端无遗留管理转发进程。镜像与日志保留。原来 active 的六个 apt timer 均已恢复并回读为 active。证据为 `src/target/klog-lab/lab-104-106/storage-final-guests.json` 与 `storage-update-timers.json`。

`cargo fmt --check`、`git diff --check` 与 `cargo clippy -p klog -p klog_daemon --all-targets --offline --no-deps` 通过；既有依赖/公共夹具告警保留，日志 `/tmp/klog-storage-clippy-final-v3.log`。未执行完整 workspace 测试、全量 BuckyOS 构建、系统 Zone DV 或独立物理故障域测试。

## 恢复边界与后续

这些测试自动执行了修复卷与重启等外部运维动作，不能据此声称 klog 已无人干预自愈。网络恢复后的 Raft 收敛可自动完成；只读/EIO/空间不足仍需恢复存储条件，再由外部 supervisor 或管理员重启。klog 尚未接入系统 supervisor，不自动重新 bootstrap。

后续优先在现有三台 VM 上做 2 万条起步的大状态 purge 后快照追赶，采集 RSS、临时空间、追平时间、并行业务延迟，加入 meta/CAS 历史；通过资源准入后再扩 10 万/50 万。继续补预留成功后归档/解包中途的 ENOSPC，以及状态库等更多位置的 EIO。最后安排固定配置多轮、长跑和独立物理故障域。

本轮无新依赖，不改变 kRPC/SDK、身份、持久格式、构建安装清单或 scheduler。已检索 doc/zh_CN、sdk/zh_CN 与 buckyos_admin：klog 未接入/不随系统发布、system-config 直接依赖 etcd 的描述仍成立，无用户 CLI/系统手册或翻译变更。内部设计已同步测试入口、恢复边界与持久化顺序。
