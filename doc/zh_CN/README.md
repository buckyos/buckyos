# BuckyOS 架构设计

[English](../README.md) | **简体中文** | [Français](../fr/README.md)

这里讲 BuckyOS 是怎么设计的，读者是想了解它如何工作的贡献者和开发者。文章与当前实现一致；尚未实现的内容写在标为“规划”的段落里。

想在 BuckyOS 上开发应用，从[面向开发者的文档](../../sdk/zh_CN/README.md)读起。

## 概述

| 文章 | 内容 |
| --- | --- |
| [BuckyOS 概述](overview.md) | BuckyOS 是什么、核心概念、和常见系统有什么不同。从这里开始 |
| [分层设计](architecture-layers.md) | 协议层、内核、框架服务、应用层，以及层与层之间的依赖 |
| 要解决的问题：自由互联网 | 撰写中 |
| 要解决的问题：AI 时代的软件 | 撰写中 |
| [协议层：自由互联网](protocol-open-internet.md) | DID、BNS：不依赖平台的身份、名字和可访问的 Zone |
| [协议层：(Agent) Content Network](protocol-content-network.md) | 内容怎么发布、收录、消费和确权 |
| [内核：system-config](kernel-system-config.md) | Zone 的 KV 真相源 |
| [内核：调度器](kernel-scheduler.md) | 从现状推导出各节点的目标状态 |
| [内核：RDB、DFS 与 NamedStore](kernel-storage.md) | 数据分几类、各放在哪里 |
| [内核：cyfs-gateway](kernel-gateway.md) | NodeGateway、ZoneGateway 与隧道 |
| [框架服务](frame-services.md) | 内核之上的系统服务层的边界和约定 |
| [应用层：应用分类](app-layer.md) | 系统怎么承载各类应用 |
| [AI OS 概述](aios-overview.md) | Agent Loop、AICC、Agent 工具、AiWorkspace、Agent 网络 |

## 核心组件

| 文章 | 内容 |
| --- | --- |
| [内核流程：启动引导](flow-boot.md) | 分布式系统需要外部信息才能启动：激活与引导 |
| [内核流程：调度器的驱动力](flow-scheduler-loop.md) | 什么触发一轮调度，结果怎么收敛到节点 |
| [内核流程：kRPC 端到端](flow-krpc.md) | 一次系统调用从登录到返回的全过程 |
| [内核流程：kevent 与 kmsg](flow-kevent-kmsg.md) | 事件通知与可靠消息 |
| [rtcp：基于 DID 的 TLS](rtcp.md) | 不依赖 CA 证书的设备间加密连接 |
| [CYFS 协议：新的 Content Network](cyfs-protocol.md) | 对象 ID、标准对象和 `/ndn/` 读取，以及哪些部分还在规划 |
| [权限与隐私](permission-and-privacy.md) | 身份、登录、RBAC 与用户数据的边界 |

## AI OS、AiWorkspace 与系统服务

| 文章 | 内容 |
| --- | --- |
| [xllm：LLM Context](xllm-llm-context.md) | xllm 总述；一次模型调用的输入怎么构造 |
| [xllm：Agent Runtime](xllm-agent-runtime.md) | Agent 怎么被加载和驱动 |
| [xllm：cmd_skills](xllm-cmd-skills.md) | skill 手册的机制 |
| [Agent Session：AI OS 里的进程](agent-session.md) | Session 的模型：状态、输入、控制与恢复 |
| [AiWorkspace：给 code agent 的更高抽象](aiws-for-code-agents.md) | 为什么 AiWorkspace 更适合 code agent 开发应用 |
| [AiWorkspace](aiworkspace.md) | 人和 Agent 一起编辑的结构化工作区 |
| [系统默认服务](system-services.md) | 每个系统服务做什么、入口和数据位置 |

## 可复用的基础设施

写通用功能之前先查这两篇，避免重复实现。

| 文章 | 内容 |
| --- | --- |
| [可复用的能力：开发应用](reuse-for-apps.md) | 应用常见的需求，用 SDK 的哪个接口或哪个系统服务 |
| [可复用的库：开发系统服务](reuse-for-services.md) | 系统服务常见的需求，用四个仓库里的哪个 Rust 库 |

## 参考

| 文章 | 内容 |
| --- | --- |
| [术语表](glossary.md) | 中英法对照的术语 |
| [许可证与发行材料](licensing.md) | 许可证、发行包里的许可证材料与对应源码 |
