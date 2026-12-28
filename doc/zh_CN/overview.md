# BuckyOS 概述

这是 BuckyOS 文档的入口，写给第一次接触 BuckyOS 的工程师和第三方开发者。读完这篇，你会知道 BuckyOS 是什么、给谁用，认识 Zone、OOD、DID 等几个核心概念，了解系统由哪几层组成、和熟悉的系统相比哪里不一样，并知道接下来该读哪一篇。

## BuckyOS 是什么

BuckyOS 是一个开源的个人 AI 操作系统。它把一个人（或一个家庭、一个小团队）拥有的设备组织成一个 Zone，也就是由所有者自己掌控的个人云，在上面统一管理身份、应用、数据和 AI Agent。

今天，人们的身份、数据和常用服务大多放在平台那里。BuckyOS 想让普通人不依赖平台也能拥有自己的身份、服务和数据，并让 AI Agent 在用户自己的设备上、用用户自己的数据工作。

它的使用者是没有运维能力的普通人，所以“零运维”是设计上的首要约束：激活、联网、证书、升级、权限这些通常要管理员处理的事，都要由系统自动完成。

BuckyOS 有几种交付形态：

- 标准版：由硬件厂商预装出厂，面向个人和家庭。不带后缀的“BuckyOS”指的就是它。
- 企业版：由系统集成商为组织部署，支持多用户，内核与标准版相同。
- BuckyOS Desktop：装在 Mac、Windows 上的桌面应用，始终是一个单节点的 Zone。

除此之外，读者还包括为 BuckyOS 开发应用、Agent 和扩展的第三方开发者，以及系统本身的贡献者。

## 核心概念

Zone：用户拥有的逻辑云，是 BuckyOS 管理和调度的基本范围。一个 Zone 有一个所有者、一个域名（例如开发环境里的 `test.buckyos.io`）和一组设备。应用通过 Zone 域名的子域名访问，例如 `https://<应用名>.<Zone 域名>/`。

节点与 OOD：Zone 里的每台设备是一个节点（node）。OOD（Owner Online Device）是承载 Zone 核心服务（system-config、调度器、verify-hub 等）的节点，其他节点负责运行应用和服务。当前实现中，一个 Zone 有一个 OOD。

> **规划（部分实现）：** 一个 Zone 可以有 2n+1 个 OOD，核心状态在它们之间复制，少数 OOD 故障时 Zone 仍可用。已经实现的是 OOD 之间的互相发现和加密隧道；每个 OOD 上的 system-config 仍是独立的单机存储，OOD 之间不复制数据。

ZoneGateway 与 NodeGateway：ZoneGateway 是 Zone 对外的入口，负责公网访问、TLS 终止和按子域名路由，通常由 OOD 兼任。NodeGateway 是每个节点本地的网关，也就是本机的 cyfs-gateway，统一入口是 `http://127.0.0.1:3180`。程序调用别的节点上的系统服务时，只需访问本机的 `http://127.0.0.1:3180/kapi/<服务名>`，由网关经加密隧道转发到服务所在的节点。

SN（Super Node）：公网上的协助节点，为没有公网 IP 的 Zone 提供动态域名、证书挑战和中继。SN 是可选的。

DID：去中心化身份标识。所有者、设备、Zone、Agent 和应用都有自己的 DID，例如设备的 `did:web:ood1.test.buckyos.io`。DID 解析出的 DID 文档里有公钥，设备之间据此互相认证。BuckyOS 的身份不依赖任何平台账号。

## 整体分层

BuckyOS 分为四层，上层依赖下层：

- 协议层：在 Zone 之间、Zone 与外部之间也成立的协议，包括身份 DID、名字系统 BNS、基于 DID 的隧道协议 rtcp，以及内容网络协议 CYFS。
- 内核：Zone 能运转之前必须工作的部分，包括每个节点上的 node-daemon 和 cyfs-gateway，以及 system-config、调度器、verify-hub、存储和 kRPC 等通信机制。
- 框架服务：内核之上、多个应用共用的通用能力，例如统一的 AI 调用入口 AICC、消息中心、文件服务和应用仓库。
- 应用层：用户安装的应用、Agent，以及装进各个服务的扩展包。

整个系统靠一个简单的控制环运转：system-config 保存 Zone 的全部状态；调度器从中推导出每个节点该运行什么、服务在哪里、谁有什么权限，再写回 system-config；每个节点上的 node-daemon 读取属于自己的那份配置，把节点拉到目标状态。

各层的细节和依赖关系见 [分层设计](architecture-layers.md)。

## 和常见系统有什么不同

| 对比对象 | 它们通常的做法 | BuckyOS 的做法 |
| --- | --- | --- |
| 单机自建服务 | 一台机器跑若干服务，账号、证书、备份、升级各管各，靠人维护 | 多台设备组成一个 Zone；登录和权限由系统统一提供，应用不必自建账号体系；每个用户安装的应用是各自独立的实例；安装和升级走系统的包管理与调度 |
| Kubernetes | 期望状态加控制器收敛；假设机房网络稳定、有运维团队；调度器主要决定放置，服务发现、网络暴露、权限由不同组件分别负责 | 同样是期望状态加收敛，但调度器一次推导出实例放置、服务地址、权限策略和网关配置，写回同一个 KV 存储；默认设备在 NAT 后、没有公网 IP，网关和隧道在主链路上；目标是没有运维人员 |
| 家用 NAS | 单台设备，外部访问靠厂商的云中继或手工端口映射 | 以 Zone 为单位管理多台设备；外部访问、内网访问和跨网段访问都通过网关和统一的服务信息完成；Zone 有自己的域名和证书 |
| P2P 应用 | 每个应用自带节点发现、身份和 NAT 穿透 | DID 身份、跨 NAT 的加密隧道和内容寻址由系统提供，应用本身可以只是普通的 HTTP 服务 |

还有一点不同：Zone 内部的调用也要验证身份。系统服务的接口要求调用方带上 verify-hub 签发的会话令牌，再按权限策略检查“哪个用户、通过哪个应用”在做这件事；节点之间的转发走加密隧道。BuckyOS 不把“在内网”当作可信的理由。权限边界的细节和目前的例外见 [权限与隐私](permission-and-privacy.md)。

## AI OS

AI OS 是 BuckyOS 里让 Agent 成为一等公民的部分：每个 Agent 有自己的 DID，作为应用由 Agent 运行时 OpenDAN 加载运行，通过 AICC 调用模型，在 AiWorkspace（AI 工作区）里和人一起工作。详见 [AI OS 概述](aios-overview.md)。

## 接下来读什么

- 想理解系统怎么构成：先读 [分层设计](architecture-layers.md)，再读 [内核：system-config](kernel-system-config.md)、[内核：调度器](kernel-scheduler.md) 和 [内核流程：启动引导](flow-boot.md)。
- 想理解网络与身份：[协议层：自由互联网](protocol-open-internet.md)、[rtcp：基于 DID 的 TLS](rtcp.md)、[权限与隐私](permission-and-privacy.md)。
- 想开发应用：[快速了解 BuckyOS](../../sdk/zh_CN/buckyos-in-brief.md)、[搭建开发环境](../../sdk/zh_CN/dev-environment.md)、[App 类型：应该开发哪一种](../../sdk/zh_CN/app-types.md)；系统怎样承载各类应用见 [应用层：应用分类](app-layer.md)。
- 想了解 Agent 与 AI：[AI OS 概述](aios-overview.md)。
- 遇到不认识的词：[术语表](glossary.md)。

## 对应实现

- `src/kernel/`：内核服务与库
- `src/kernel/node_daemon/`：node-daemon，每个节点上的收敛进程
- `src/kernel/sys_config_service/`：system-config 服务
- `src/kernel/scheduler/`：调度器
- `src/kernel/verify_hub/`：verify-hub，登录与会话令牌
- `src/kernel/buckyos-api/src/runtime.rs`：服务发现与 NodeGateway 默认入口 `3180`
- `src/kernel/buckyos-api/src/rbac_config.rs`：默认权限策略
- `src/frame/`：框架服务
- `src/apps/`：内置应用包
- cyfs-gateway 仓库：网关、rtcp、BNS、SN
- buckyos-base 仓库的 `src/name-lib/`、`src/name-client/`：DID 与名字解析
- cyfs-ndn 仓库：CYFS 与 NamedStore

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [系统架构设计导读](../../design/arch/README.md)
- [总览与设计差异点](../../design/arch/01_overview.md)
- [网络与访问](../../design/arch/06_network_and_gateways.md)
- [身份与权限](../../design/arch/07_identity_and_rbac.md)
