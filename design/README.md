# 内部设计文档

这里是 BuckyOS 各模块的内部设计文档：需求、方案、协议细节、数据 schema，以及模块的开发说明。

- **可能滞后于实现。** 这些文档写于各自的开发阶段，之后的实现可能已经改变。当前行为以代码为准。
- **只有中文，不翻译。**
- **定稿的设计在 [`doc/`](../doc/) 和 [`sdk/`](../sdk/)。** `doc/` 是 BuckyOS 的架构设计，`sdk/` 面向第三方开发者，它们与当前实现保持一致，并有英文和其他语言的译文。第一次了解 BuckyOS，请从那里读起。
- **实现阶段的讨论在 [`notepads/`](../notepads/)**：TODO、review、实施记录。

新的模块设计文档写在 `design/<module>/`。文章被 `doc/`、`sdk/` 里的新文章完全取代时，从这里删除，并改掉对它的引用。

## 旧路径

这个目录原来叫 `doc/`，2026-12 改名为 `design/`。`notepads/`、`product/`、`proposals/` 等旧记录里写的 `doc/<x>`，现在是 `design/<x>`。以下几项例外：

| 旧位置 | 现在的位置 |
| --- | --- |
| `doc/licensing.md` | 中文原稿在 `doc/zh_CN/licensing.md`；`doc/licensing.md` 是它的英文译文，发行包把它作为 `SOURCE.md` |
| `doc/user/dns-providers/` | `sdk/zh_CN/enterprise/dns-providers/`（英文在 `sdk/enterprise/dns-providers/`） |
| `doc/fixtures/appdoc-v1.*` | `src/kernel/buckyos-api/testdata/` |
| `doc/opendan/protocol/fixtures/`、`schema/` | `test/opendan/fixtures/`、`test/opendan/schema/` |
| `doc/workspace/hello-controls/`、`control-examples/` | `src/frame/aiworkspace/examples/` |
| `doc/aicc/protocol_clients.md`、`provider_operation_bindings.md` | `src/frame/aicc/` |
| `doc/aicc/aicc_e2e_test_requirements.md` | `test/aicc_test/acceptance/` |
| 根目录的 `buckyos介绍.md`、`Project templates.md`、`no_useAGENTS.md` | `design/archive/` |

## 已被新文章取代的文档

下面这些文档的内容已经全部写进 `doc/`、`sdk/` 的文章，已从这里删除：

| 原文档 | 取代它的文章 |
| --- | --- |
| `user/自备证书.md` | [`sdk/zh_CN/enterprise/custom-cert.md`](../sdk/zh_CN/enterprise/custom-cert.md) |
| `port_usage.md` | [`sdk/zh_CN/enterprise/paths-and-ports.md`](../sdk/zh_CN/enterprise/paths-and-ports.md) |
| `sdk/conversation-embed.md` | [`sdk/zh_CN/app-conversation-embed.md`](../sdk/zh_CN/app-conversation-embed.md) |
| `arch/02_boot_and_activation.md` | [`doc/zh_CN/flow-boot.md`](../doc/zh_CN/flow-boot.md) |
| `arch/03_system_config.md` | [`doc/zh_CN/kernel-system-config.md`](../doc/zh_CN/kernel-system-config.md) |
| `arch/04_scheduler.md` | [`doc/zh_CN/kernel-scheduler.md`](../doc/zh_CN/kernel-scheduler.md)、[`doc/zh_CN/flow-scheduler-loop.md`](../doc/zh_CN/flow-scheduler-loop.md) |
| `sdk/skill-dev-quickstart.md` | [`sdk/zh_CN/app-skills.md`](../sdk/zh_CN/app-skills.md) |
| `sdk/用任意docker快速创建app.md` | [`sdk/zh_CN/app-port-existing.md`](../sdk/zh_CN/app-port-existing.md) |

## 目录

| 目录 | 内容 |
| --- | --- |
| [`arch/`](arch/) | 系统架构：启动与激活、system-config、调度器、网络与网关、身份与权限、API Runtime 等 |
| [`klog/`](klog/README.md) | Raft 日志组件、系统接入契约、生命周期和故障验证 |
| [`sdk/`](sdk/) | SDK、runtime、App 开发与打包的说明 |
| [`pikg/`](pikg/) | PIKG 包格式与类型 |
| [`aicc/`](aicc/) | AICC：协议客户端、Provider、路由、计费 |
| [`llm_context/`](llm_context/) | xllm 与 LLM Context |
| [`opendan/`](opendan/) | OpenDAN：Agent Session、运行时与协议 |
| [`workspace/`](workspace/) | AiWorkspace |
| [`app_service/`](app_service/) | App 的安装、加载与容器 |
| [`message_hub/`](message_hub/) | 消息中心与自托管群 |
| [`homestation/`](homestation/) | HomeStation |
| [`control_panel/`](control_panel/)、[`desktop/`](desktop/) | 控制面板与 Desktop |
| [`nfs_server/`](nfs_server/)、[`repo_service/`](repo_service/)、[`task_mgr/`](task_mgr/)、[`workflow/`](workflow/) | 各系统服务 |
| [`ai-canvas/`](ai-canvas/) | AI Canvas 的端到端评测 |
| [`testing/`](testing/)、[`CI/`](CI/) | 测试与 CI |
| [`archive/`](archive/) | 不再维护的旧文件 |
