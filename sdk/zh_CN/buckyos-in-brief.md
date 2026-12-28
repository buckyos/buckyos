# 快速了解 BuckyOS

这篇文章写给打算在 BuckyOS 上开发应用的开发者。读完你会知道：BuckyOS 是什么；把应用交给 BuckyOS 运行，和把服务部署到云上有哪些不同；一个应用从写代码到被用户用上要经过哪些步骤；接下来该读哪几篇文档。

## BuckyOS 是什么

今天的软件大多是服务：程序跑在厂商的服务器上，数据也留在那里。BuckyOS 把这套服务端环境搬到用户自己的设备上。用户安装 BuckyOS 并激活，得到一个 Zone，再往 Zone 里安装应用，用浏览器或客户端使用。

几个基本概念：

- Zone：属于同一个所有者的一组设备，组成一个逻辑上的云，是 BuckyOS 管理和调度的基本范围。每个 Zone 有自己的域名（例如本机开发环境用的 `test.buckyos.io`）和 DID（去中心化身份标识）。
- 节点与 OOD：Zone 里的每台设备是一个节点。承载 system-config、调度器等核心服务的节点叫 OOD（Owner Online Device）。最简单的 Zone 只有一台 OOD。
- ZoneGateway 与 SN：ZoneGateway 是 Zone 对外的入口，负责 TLS 终止和按子域名路由。设备没有公网 IP 时，由公网上的 SN（Super Node）协助解析和中继。
- 系统服务：随系统安装的一组服务，例如登录与会话（`verify-hub`）、文件（`nfs-server`）、消息与通知（`msg-center`）、AI 调用（AICC，AI Compute Center）、任务（`task-manager`）、AI 工作区（`aiworkspace`）。应用通过 SDK 调用它们。
- Desktop：在浏览器里打开 Zone 的根域名，看到的是 BuckyOS 的网页桌面，它同时是控制面板。应用可以在 Desktop 的窗口里打开，也可以在自己的子域名下单独打开。

BuckyOS 还内置了 Agent 的运行环境 OpenDAN 和系统自带的 Agent 模板 Jarvis。Agent 在 BuckyOS 里是和用户、应用并列的角色，后面单独讲。

## 和“部署到云上”有什么不同

| | 部署到云上 | 安装进 BuckyOS |
| --- | --- | --- |
| 开发者交付什么 | 一个运行中的服务 | 一个 `.pikg` 包 |
| 谁来运行和维护 | 开发者 | 用户的 Zone：调度器决定在哪个节点运行，node-daemon 负责拉起 |
| 有几份 | 所有用户共用一套 | 每个 Zone 一份，Zone 里每个用户一个应用实例 |
| 账号 | 应用自建，或接第三方登录 | Zone 的账号，系统统一登录 |
| 数据在哪里 | 开发者的数据库 | 用户的 Zone |
| 入口 | 自己的域名 | `<名字>.<Zone 域名>`，系统服务在 `/kapi/<服务名>` |

### 应用装进用户自己的 Zone

应用以 `.pikg` 包的形式交付。Zone 管理员安装它；管理员的读写 Agent 也可以替主人安装风险等级不高的包。装好以后，应用成为某个用户的应用实例，标识是 `<AppId>@<用户>`，例如 `text-editor.buckyos.bns.did@devtest`。

应用跑在哪个节点上由调度器决定，节点上的 node-daemon 把它维持在期望的状态。端口不是写死的：包里声明服务在容器或进程内监听的端口，对外地址由安装和调度分配。

这带来几处设计上的差别：

- 没有中心服务器。同一份代码在许多 Zone 里各跑一份，每份只服务一个 Zone 的用户。
- 升级由用户的 Zone 执行。数据目录跨版本保留。单节点脚本应用可以[声明受管 SQLite 的升级路径](app-script-host.md#让脚本应用迁移受管-sqlite)，在服务启动前准备新库，也可以在开放服务后继续补录。应用负责业务校验。其他私有数据由应用自行处理。切换后回退须保证当前数据可读写。
- 你登录不到用户的环境里排错。开发阶段在自己的开发 Zone 上调试：系统服务的日志用 `buckyos log` 查看，应用自己的日志在运行它的节点上（见[脚本应用：日志](app-script-host.md#日志)）。

### 用户的身份和数据

账号属于 Zone，不属于应用。应用不需要自己做注册和登录，也接触不到用户的密码：页面通过 SDK 跳转到 Zone 的登录页，登录成功后回到应用，此后的请求带着 verify-hub 签发的会话令牌。

数据也留在用户的 Zone 里。应用自己的持久数据放在运行环境给出的目录 `BUCKYOS_DATA_DIR`，它按用户和应用隔离（宿主机上是 `$BUCKYOS_ROOT/data/home/<用户>/.local/share/<AppId>/`），跨版本不变。用户的文件、消息等属于用户，应用要用时在包里声明权限（`permissions`），例如访问用户主目录的 `user/home`、给用户发通知的 `msg-center/notify`，安装时由管理员批准。卸载应用时，管理员要明确选择保留还是删除它的数据。

所以设计应用时要假设数据就在用户手里：不要把“数据同步回开发者的服务器”当作前提。

### Zone 内的统一入口和登录

Zone 里的 HTTP 访问都经过网关（cyfs-gateway）。每个应用分到一个子域名，形如 `<名字>.<Zone 域名>`，例如 `text-editor.test.buckyos.io`，实际分到的名字以 `buckyos app status` 输出里的 `web_hosts` 为准。系统服务都挂在 `/kapi/<服务名>` 下，在任何一个应用的子域名下都能访问，所以网页里的 SDK 调用系统服务是同源请求。

对不允许访客的应用，网关在请求到达应用之前检查登录，没有登录的浏览器被转到 Zone 的登录页，登录后再跳回。应用的服务端进程不走公网，而是访问所在节点的 NodeGateway，身份来自 node-daemon 启动它时注入的环境变量。登录、令牌和调用路径的细节见 [BuckyOS Runtime](runtime.md)。

### Agent 是一等公民

Agent 有自己的 DID，由 OpenDAN 加载运行。它属于某个用户（它的主人），在主人授予的权限内替主人做事：在 MessageHub 里和主人对话、读写 AiWorkspace（人和 Agent 一起编辑的结构化工作区）、调用系统服务。

Agent 用的工具和人用的是同一套：`buckyos` 命令行工具，以及用 TypeScript 写的 Agent 工具。对开发者来说，这意味着：

- 应用的功能如果能通过接口或命令完成，Agent 就有机会使用它。教 Agent 使用的办法是写 skill：一份纯文本的操作手册，打成 `agent_skills` 包装进 Agent。
- 为 AiWorkspace 写的控件和模板，人和 Agent 都能用。
- 应用自己也可以用 AI：通过 AICC 调用 Zone 里配置好的模型，或者用 SDK 里的 xllm 在网页中运行一个带工具的 Agent 循环。

## 一个应用从开发到被使用

```mermaid
flowchart LR
  A[选类型] --> B[用 SDK 写代码] --> C[pikg 打包] --> D[开发 Zone 上安装测试] --> E[交给用户安装] --> F[用户和 Agent 使用]
```

1. 选类型。只有前端、要写一点后端、已有服务端程序、给 AiWorkspace 写控件，各有对应的类型，见 [App 类型](app-types.md)。
2. 写代码。在项目里 `npm install buckyos`，同一个包提供 SDK 和 `buckyos` 命令。推荐用 TypeScript，原因见 [优先使用 TypeScript 进行开发](typescript-first.md)。
3. 打包。`buckyos pikg init` 生成打包元数据 `dapp_meta/`，`pikg build`、`pikg pack` 产出 `.pikg`，`pikg info` 离线校验。这几步不需要运行中的 Zone。需要证明发布者身份时，用 `pikg sign` 签名。
4. 在开发 Zone 上测试。首次安装先 `buckyos app fetch <包> --plan <计划文件>` 生成安装计划，再 `buckyos app install <包> --plan <计划文件>`。之后改代码、升版本号、重新打包，再 `buckyos app install <新包>` 就是升级。版本号相同而内容不同的包会被拒绝。
5. 交给用户。可以直接发送 `.pikg`，也可以先用 `buckyos app publish` 上架，再到“应用服务 → 我上架的包”找到对应版本，选择“分享此版本 → 创建安装链接”，复制给试用者。每条链接只提供创建时选中的版本。试用者从分享页下载包，在自己的 Desktop 里打开 `.pikg`，由管理员核对签名人、版本、风险和权限后确认安装。管理员也可以用命令行安装下载的文件。

   > **规划（部分实现）：** 安装端已经能按 App DID（形如 `did:bns:<名字>.<发布者>`）解析应用目录、检查更新；把包发布到其他 Zone 也能取到的位置、更新 BNS 记录，目前还没有命令。现在分发应用就是分发 `.pikg` 文件或下载地址。

6. 被使用。用户从 Desktop 打开应用，或直接访问它的子域名；Agent 按 skill 使用它。

## 接下来读什么

- [搭建开发环境](dev-environment.md)：准备一个能装应用的开发 Zone、CLI 和 SDK。
- [App 类型：应该开发哪一种](app-types.md)：六种应用类型的对比和选择。
- [BuckyOS Runtime](runtime.md)：应用怎么拿到身份、登录、找到并调用系统服务。
- [优先使用 TypeScript 进行开发](typescript-first.md)：SDK 的安装和最小示例。
- [BuckyOS 概述](../../doc/zh_CN/overview.md)：从系统设计的角度了解 BuckyOS。

## 对应实现

- `src/kernel/buckyos-api/src/app_upgrade.rs` 和 `../buckyos-websdk/src/node.ts` 提供脚本应用的升级接口。

- `src/kernel/node_daemon/src/app_loader.rs`：应用的运行方式、注入的环境变量、数据目录
- `src/rootfs/etc/boot_gateway.yaml`：网关按子域名和 `/kapi/<服务名>` 转发、对应用的登录检查与重定向
- `src/kernel/scheduler/`：调度器，决定应用实例在哪个节点运行、生成网关的应用路由
- `src/kernel/verify_hub/`：登录与会话令牌
- `src/frame/control_panel/src/app_install_frontdoor.rs`：安装前门，谁能安装、检查与提交
- `src/frame/control_panel/src/app_shelf.rs`：`app publish` 上架到本 Zone 的 Repo
- `src/frame/desktop/src/sysdlg/app_installer/`：系统统一的安装对话框
- `src/kernel/buckyos-api/src/permission.rs`：应用可以声明的权限
- `src/kernel/buckyos-api/src/pikg_trust.rs`：包的版本规则、安全等级与风险等级
- `src/frame/opendan/`、`src/frame/aicc/`、`src/frame/aiworkspace/`、`src/frame/msg_center/`：Agent 运行时、AICC、AiWorkspace、消息中心
- buckyos-websdk `cli/modules/pikg.ts`、`cli/modules/app.ts`：`buckyos pikg` 与 `buckyos app` 命令

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [PIKG 文档总览](../../design/pikg/README.md)
- [PIKG 类型登记表](../../design/pikg/types.md)
- [第三方应用开发：从 HTTP Server 到本地 DV 测试](../../design/sdk/app-dev-quickstart.md)
- [《BuckyOS 设计与实现》（未完成）](<../../design/sdk/introduce/README.md>)
