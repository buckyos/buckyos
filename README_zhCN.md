# BuckyOS Beta2.2 (0.7.1)

[English](README.md) | **简体中文** | [Français](README_fr.md)

BuckyOS 是一个开源的个人 AI 操作系统，将你的设备、应用、数据和 AI Agent 整合到一个 **Zone** 中，构成由你掌控的个人云。

当前源码面向 **Beta2.2 / 0.7.1**。从第一个公开发布版 0.7.0 起，可以直接覆盖安装升级到新版本。早于 0.7.0 的预发布版本需要先卸载再安装。

## 文档

| | |
| --- | --- |
| [架构设计](doc/zh_CN/README.md)（`doc/`） | BuckyOS 是怎么设计的：协议层、内核、框架服务、应用与 AI OS。从[概述](doc/zh_CN/overview.md)读起。 |
| [开发者文档](sdk/zh_CN/README.md)（`sdk/`） | 给第三方开发者：[快速了解 BuckyOS](sdk/zh_CN/buckyos-in-brief.md)、[搭建开发环境](sdk/zh_CN/dev-environment.md)、[选择 App 类型](sdk/zh_CN/app-types.md)、[部署与运维](sdk/zh_CN/enterprise/README.md)。 |

两者都先用中文写，再译成英文和法文。各模块的内部设计文档在 [`design/`](design/README.md)（中文，可能滞后于代码）；贡献者的工作流程见 [`harness/`](harness/README.md) 和 [`AGENTS.md`](AGENTS.md)。

## Beta2.2 的主要功能

- **Web Desktop 与 Control Panel**：统一的桌面环境，支持应用窗口、设置、用户与 Agent 管理、AI Center、Task Center 和应用管理。
- **FileBrowser 与 Preview**：内置文件浏览和预览界面。FileBrowser 通过 `nfs-server` 执行文件操作，后台复制任务由 Task Manager 管理。
- **MessageHub 与 Message Center**：内置消息应用，以 `msg-center` 为后端，支持会话历史、附件、已读状态，以及会话归档、恢复和删除。服务层提供基于 DID 的收发箱、联系人、自托管群组、原生消息通信和 Telegram 通道。
- **OpenDAN 与 Jarvis**：OpenDAN 是基于 Rust 的 Agent Runtime，支持可配置的会话类别与行为循环、记忆和工作区工具、消息与事件路由、任务委派，以及请求人工输入。Jarvis 是系统内置的 Agent 模板，以带版本号的 `.pikg` 应用包交付，提示词、行为配置和翻译资源位于 [`src/apps/jarvis_agent/agent`](src/apps/jarvis_agent/agent)。
- **AI Compute Center（AICC）**：提供服务商与模型管理、逻辑模型路由、用量日志，以及文本和媒体能力的适配器。桌面中的 AI Center 提供相应的管理界面。
- **Workflow 与 Task Manager**：支持工作流定义与运行、计划任务、任务进度与控制，以及人工审批或介入。Workflow 和 OpenDAN 与 Task Manager、`kevent` 集成，交换任务状态更新。
- **应用交付与 SDK/CLI**：支持 `.pikg` 包、经过校验的安装计划、按用户区分的应用实例和网关路由。见 [App 类型](sdk/zh_CN/app-types.md)。TypeScript SDK 与 `buckyos` CLI 一起构建并随系统分发；Rust 服务使用 `buckyos-api`。
- **系统基础设施**：`system-config`、调度器和 `node-daemon` 管理系统目标状态与部署；`verify-hub` 和 RBAC 负责登录与授权。`kmsg` 和 `kevent` 提供消息与事件通知，`repo-service` 和命名对象存储支持内容交付。
- **开发工作流**：包含各平台的构建与打包流水线、本地开发验证（DV）测试，以及 [`harness/`](harness/README.md) 中的贡献者指南。

### 当前限制与进行中的工作

Beta2.2 仍在持续完善。服务或界面的存在并不代表所有规划能力均已完成：

- 当前运行的 Workflow 服务将定义、运行状态和对象存储保存在内存中。计划任务定义已镜像到 Task Manager，但工作流的持久化恢复，以及 `func::*` 到调度器的调用链路仍待完成。
- 调度器已有 FunctionObject/Thunk 支持，但核心中仍保留 OPTask，尚未完成用 Function Instance 替代 OPTask 的计划。
- Telegram 是当前仓库已实现的外部消息通道。Lark 和其他外部通道仍属于后续工作。

**欢迎提交 issue 和 pull request，一起构建下一代个人 AI 操作系统。**

## 开始使用

开发 Windows 版时，官方推荐在 Windows 上构建和调试。日常使用 Linux 的贡献者也可以[交叉编译 Windows x64 Lite 开发包](sdk/zh_CN/dev-windows-cross-build.md)，只在测试时使用 Windows 虚拟机。

要在 Linux 构建机上生成节点程序、Docker 镜像、安装包或 Windows 开发包，见[在 Linux 上构建 BuckyOS 全部产物](sdk/zh_CN/dev-linux-build.md)。构建机可以不安装或启动 BuckyOS。

下面是在 macOS 或 Linux 上得到一个本地开发 Zone 的最短路径。依赖要求、Windows、其他配置组以及每一步做了什么，见[搭建开发环境](sdk/zh_CN/dev-environment.md)。

```bash
# 把几个仓库克隆到同一个父目录（main 分支）
git clone --branch main https://github.com/buckyos/buckyos.git
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
cd buckyos
python3 devenv.py            # 准备 Rust、Node.js/pnpm、Deno、uv、Docker 等构建依赖
```

`devenv.py` 把 uv 和 Deno 装在你的主目录下，运行它的那个终端还找不到它们。新开一个终端，进入放这两个仓库的目录，再继续：

```bash
# 构建并安装 cyfs-gateway
cd cyfs-gateway/src
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-build
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-install --app=cyfs-gateway

# 构建 BuckyOS
cd ../../buckyos/src
uv run buckyos-build.py

# 拉取 Agent 和脚本应用运行用的工作镜像，BuckyOS 不会自己拉取（ARM64 上是 latest-aarch64）
sudo docker pull paios/aios:latest-amd64

# 安装并启动预配置的开发 Zone
uv run start.py --all
uv run check.py --wait 60
```

`start.py --all` 是全新安装：删除并重新生成配置、身份、日志和缓存。`data/` 和 `storage/` 下的用户数据会保留，除非加 `--wipe-data`。之后要装上新的构建产物并重启，用不带参数的 `uv run start.py`。开发 Zone 是 `test.buckyos.io`，所有者是 `devtest`；怎么打开和登录见[搭建开发环境](sdk/zh_CN/dev-environment.md)。

在 Mac 上，先启动 Docker Desktop，`docker pull` 前面不加 `sudo`。在没有容器运行时的 Mac 上，跳过拉取镜像这一步，给 `start.py --all` 加上 `--edition lite`。Lite 版不运行容器，只能装静态网页应用和 Deno 脚本应用。

## BuckyOS 的愿景

- `Internet is BuckyOS`：通过新的去中心化（也必然是开源的）基础设施，构建新的 dApp 生态。应用之间的信息将更加互联，模块化更好，也更适合 AI。它能够支持构建比今天复杂一个数量级的应用，同时将构建和运行成本再降低一个数量级。（生产力提升 100 倍）
- 互联网的基础设施不可以被公司掌握。去中心化的基础设施可以彻底消除平台税和不公平的平台规则。通过 Token 机制，让基础平台被开发者、传教者、所有用户和资本共同拥有，分享税收，并共同协定更公平的平台规则。
- `kill app` 的底层逻辑是“通过 LLM 解决信息筛选的匮乏”。用 AI 来构建信息是少部分人的需求，用 AI 来筛选信息则是所有人都需要的。AI 运用常识帮助用户筛选其接收的信息，解决当今社会的信息茧房问题。用户使用后效果明显，对社会有正面意义。对 AI 行业来说，通过 CYFS 链接所有用户的 KnowledgeBase 形成的语义网络，也能帮助 LLM 在实时、准确的信息基础上得到更好的结果。

## 下一代 GPL：创建全新开源协作模型

“开源组织有着悠久的历史和辉煌的成就。实践证明，仅在虚拟世界中协作，就能编写出更好的代码。我们相信软件开发工作非常适合采用 DAO 模式。我们称这种由去中心化组织共同开发软件的 DAO 为 SourceDAO。” —— 引自 CodeDAO 白皮书（[https://www.codedao.ai](https://www.codedao.ai)）

BuckyOS 的开源社区通过 DAO 的方式来运作，我们的目标是解决开源付出没有回报，甚至被白嫖的问题：

- 编码挖矿，通过利益相关提高版本发布质量
- 通过类似 GPL 的传染机制，形成上下游的共同利益结构
- 通过智能合约的自动分账，让支持世界稳定运行的基础库贡献者得到稳定且长久的收入（这是他们应得的）

治理上，通过统一持币、一致的利益关系来统一用户和开发者的共识，在共同的利益共识下做出理智的决定。（吵架也是和自己人吵架）

`公开，透明，来去自由（人人可参与），结果导向`

SourceDAO 是基于以上理念构建的开源 DAO 智能合约。更多详情请访问 [https://dao.buckyos.org/](https://dao.buckyos.org/)。

## 初步版本计划

#### 2024

- **0.1 Demo：** 2.5%（2024 年 6 月已完成）
- **0.2 PoC：** 2.5%（2024 年 9 月已完成）
- **0.3 Alpha1：** 2.5%（2024 年 12 月已完成）

#### 2025

- **0.4 Alpha2：** 2.5%（2025 年 3 月已完成）
- **0.4.1 Alpha3：** 2.5%（2025 年 9 月已完成）
- **0.5.1 Beta1：** 4%（2025 年 12 月已完成）

#### 2026

- **0.6.0 Beta2：** 4%（2026 年 4 月已完成）
- **0.7.0 Beta2.2：** 7.5%（计划于 2026 年 10 月 15 日正式上线）
- **0.8.0 Beta3：** 2.5%（完整的分布式内核版本，计划于 2026 年底上线）

**0.8.0 / Beta3** 的目标是交付完整的分布式内核，计划于 2026 年底上线。相关工作包括分布式存储集成、备份恢复、数据可靠性和系统自恢复。

## 许可证

BuckyOS 自有代码采用 GNU Affero General Public License 第 3 版（仅此版本，`AGPL-3.0-only`），全文见 [LICENSE](LICENSE)。buckyos-base、cyfs-ndn、cyfs-gateway、WebSDK、开发与安装工具等公开关联仓库的自有代码采用 Apache-2.0。第三方组件保留各自的许可证与版权声明，见 [NOTICE](NOTICE)。

分发二进制时，应提供适用许可证要求的对应源码与构建材料。通过网络提供修改后的 BuckyOS 服务时，应依 AGPLv3 第 13 条向交互用户提供该版本的对应源码。发行目录与扩展工具源码包的说明见[许可证与发行材料](doc/zh_CN/licensing.md)。

SourceDAO 描述社区治理方式；AGPL 授权不附加 Token 捐赠条件。
