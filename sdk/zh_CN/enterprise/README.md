# BuckyOS 企业版

本目录写给在服务器上部署和运维 BuckyOS 的系统集成商和管理员。这一页说明企业版是什么、和 BuckyOS 的另外两个发行版有什么不同、现在能部署的是什么，以及本目录各篇文章分别讲什么。

## 三个发行版

先解释两个词。Zone 是用户拥有的逻辑云，由属于同一个所有者的一组设备组成，是 BuckyOS 管理和调度的基本范围。OOD（Owner Online Device）是承载 system-config（Zone 的配置存储）、调度器等核心服务的节点。

BuckyOS 有三个发行版。它们的内核代码相同，区别在交付方式和使用场景：

| 发行版 | 由谁交付 | 运行在哪里 | 典型用户 |
| --- | --- | --- | --- |
| BuckyOS Desktop | 用户自己安装的桌面应用 | Mac、Windows | 个人 |
| BuckyOS（标准版） | 硬件厂商预装出厂 | 厂商指定的整机 | 个人、家庭，少量用户 |
| BuckyOS Enterprise（企业版） | 系统集成商为组织部署 | 客户现有的服务器，或新采购的服务器 | 公司、团队、机构，一个 Zone 里有多个用户 |

不带后缀的“BuckyOS”指标准版。

标准版和企业版内核相同，差别在交付链路：标准版由厂商出厂预装，用户自己处理日常运维；企业版由集成商选定硬件并上门部署，鼓励客户安排兼职的系统维护人员。用户和权限管理在两个版本上都有，企业版强调多用户是使用场景上的强调，不是技术能力的差别。

### 单节点与集群

Desktop 永远是单节点的 Zone，也不打算支持把多台 Desktop 组成集群。集群能力会渗透到调度器、存储、网关、服务高可用等几乎每一层内核，需要专门的硬件和运维约束才能做对；而 Desktop 跑在个人电脑上，电脑关机，Zone 就下线，再多副本也没有意义。

标准版和企业版现在也只能是单 OOD 的 Zone。

> **规划（部分实现）：** 标准版和企业版的目标是集群：一个 Zone 有 1 个或 2n+1 个 OOD，最多 7 个；企业版默认 3 个 OOD 起步，保证高可用。已经有的是：Zone 文档可以列出多个 OOD，多 OOD 时 OOD 会在局域网上互相发现、彼此建立 rtcp 隧道，由第一个 OOD 统一初始化。尚未实现的是：每个 OOD 上的 system-config 都是独立的单机存储，OOD 之间不复制数据，所以多 OOD 的 Zone 还不能完整运行；没有向已有 Zone 加入节点的流程；备份恢复只支持单 OOD 的 Zone。详见 [内核流程：启动引导](../../../doc/zh_CN/flow-boot.md)。

## 现在能部署的是什么

现在可以在 Linux 服务器（x86_64 或 ARM64）上安装 BuckyOS，激活后得到一个只有一个 OOD 的 Zone。内核与将来的企业版相同，部署、域名与证书、路径与端口、备份与恢复这些运维内容已经适用。本目录的文章讲的就是这种部署。

> **规划：** 企业版作为产品还在规划中，包括默认 3 个 OOD 起步的集群部署和上面列出的集群能力。

## 本目录的文章

- [企业部署指南](deploy.md)：服务器要求、构建与安装、激活、升级、卸载，以及出问题时从哪里看。
- [DNS 服务商接入](dns-providers/README.md)：使用自有域名并选“DNS API”时，各家 DNS 服务商的 token 怎么申请、填到哪里。
- [自备证书](custom-cert.md)：什么时候要上传自己的证书，证书要覆盖哪些名字，怎么上传和更换。
- [路径与端口](paths-and-ports.md)：运行时目录里每个子目录放什么，哪些端口要对外开放。
- [关键数据与备份恢复](backup-and-key-data.md)：哪些数据是关键的，怎样备份，怎样恢复到同一台或另一台机器。

想先了解 BuckyOS 本身，可以读 [BuckyOS 概述](../../../doc/zh_CN/overview.md) 和 [快速了解 BuckyOS](../buckyos-in-brief.md)。

## 对应实现

- `src/kernel/node_daemon/src/active_server.rs`：激活服务；激活出来的 Zone 只有一个 OOD（`ood1`）
- `src/kernel/node_daemon/src/finder.rs`、`src/kernel/node_daemon/src/node_daemon.rs`：多 OOD 时的局域网发现与 OOD 角色
- `src/kernel/sys_config_service/`：system-config，单机存储
- `src/kernel/scheduler/`：调度器，从 system-config 里登记的设备构造节点列表
- `src/kernel/node_updater/src/backup/export.rs`：备份导出，Zone 文档里不止一个 OOD 时拒绝
- `src/frame/control_panel/src/cluster_mgr.rs`：控制面板的集群信息，只读，没有加入节点的入口
