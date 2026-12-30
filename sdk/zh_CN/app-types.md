# App 类型：应该开发哪一种

在 BuckyOS 上，开发者交付的是一个 `.pikg` 包（BuckyOS 的包格式）。包的类型决定了它装到哪里、由谁运行、能用到系统的哪些能力。这篇文章面向准备开始写第一个应用的开发者：先用一张表对比六种常见的开发形式，再给出选择的建议，然后逐一说明每种形式适合做什么、运行在哪里、能用到什么、用哪些命令开发和打包。每一节最后链接到详细的文章。

## 对比

| 开发形式 | 适合做什么 | 运行在哪里 | 包类型（`app_type`）与子包 | `pikg init --kind` | 装到哪里 |
| --- | --- | --- | --- | --- | --- |
| AiWorkspace 扩展 | 给工作区加控件和模板，人和 Agent 一起用 | 浏览器里的 AiWorkspace 页面 | `aiws`，子包 `aiws` | `aiws-controls` | 安装者的 AiWorkspace 库 |
| 静态网页应用 | 只有前端的工具和页面 | 浏览器；网关直接提供文件 | `web`，子包 `web` | `static-web` | 用户的应用实例，有自己的子域名 |
| 脚本应用 | 需要一些后端逻辑，用 TypeScript 写 | 系统提供的脚本运行时 | `dapp`，子包 `script` | `script` | 同上 |
| 移植已有应用 | 已有的服务端程序或 Docker 镜像 | 节点上的 Docker 容器 | `dapp`，子包 `amd64_docker_image` / `aarch64_docker_image` | `docker` | 同上 |
| 自托管群扩展 | 给自己 Zone 托管的群加面板和规则 | 群主 Zone 上的一个应用，加上群的配置 | 不是单独的类型，用 `web` 或 `dapp` | 按应用本身的形式 | 应用照常安装，再写进群配置 |
| Skills | 教 Agent 完成一类事 | 不运行，由 Agent 读取 | `agent_skills`，子包 `agent_skills` | `agent-skills` | 单个 Agent |

几点说明：

- `web` 和 `dapp` 是“App 类”：安装后为某个用户产生一个应用实例（AppInstance），由调度器安排、node-daemon 拉起，每个实例有自己的子域名。`aiws` 和 `agent_skills` 不产生应用实例，分别装进 AiWorkspace 的库和某个 Agent。
- 谁能安装：Zone 管理员，在 Desktop 里或用控制面板的会话安装时要再输一次密码（sudo）；或者管理员的读写 Agent 替主人安装，前提是包的风险等级不是“高”。Skills 包只能装进主人是管理员的 Agent，由主人或主人的读写 Agent 安装。只读 Agent 不能安装。
- 风险等级由包的内容类别和签名决定。在节点上执行代码的包（`dapp`）没有签名时是“高”；只有声明式内容的 `aiws` 包无论签名都是“低”。安装对话框会显示安全等级和风险等级。

## 怎么选

按“最少需要什么”往下找：

1. 只是想让 Agent 学会做某件事，所需的命令或接口已经存在：写 Skills。它常和其他形式一起出现：做了一个应用，再附一份 skill 教 Agent 使用它。
2. 要做的是表格、卡片、看板这类放在工作区里、人和 Agent 一起编辑的内容：写 AiWorkspace 扩展。数据存在工作区里，不需要自己的后端。
3. 只需要前端，数据可以放在系统服务里：做静态网页应用。它没有服务端进程，安装和运行成本最低，在没有容器运行时的 BuckyOS 版本上也能装。
4. 需要自己的服务端逻辑，例如接收回调、定时处理、保存自己的状态：做脚本应用，用 TypeScript 写。系统负责准备运行环境，你不需要构建镜像。
5. 已经有一个服务端程序，或者依赖特定的语言、系统库：打包成 Docker 镜像移植过来。它只能在有容器运行时的节点上运行。
6. 功能和群有关，例如在群里加一个面板、在入群或发言前做检查：做自托管群扩展。它底下仍然是第 3、4 或 5 种应用。

如果拿不准，先从静态网页应用或脚本应用开始：二者都用 TypeScript 和同一个 SDK，网页部分的代码可以通用。

## 共同的开发流程

各种形式的打包方式基本相同（AiWorkspace 扩展从工作区导出打包，Skills 另有检查命令，见各自一节）。在项目根目录执行：

```bash
npm install buckyos                       # SDK 和 buckyos 命令在同一个 npm 包里
npx buckyos pikg init . --kind script --owner did:bns:alice --source ./app
npx buckyos pikg doctor                   # 检查元数据和源码目录
npx buckyos pikg build                    # 生成 dapp_dist/：AppDoc 和各子包
npx buckyos pikg pack                     # 产出 dapp_dist/<名字>-<版本>.pikg
npx buckyos pikg info dapp_dist/<名字>-<版本>.pikg   # 离线校验包
```

`pikg init` 写两个文件：`dapp_meta/app.json`（应用元数据，会成为 AppDoc）和 `dapp_meta/pikg.json`（子包从哪里来）；AiWorkspace 扩展、Skills 等类型的源码目录还不存在时，它另外写一个骨架。`dapp_meta/` 要提交到版本库；`dapp_dist/` 每次构建重新生成。应用的标识由 `--owner` 和名字推出：名字 `notes`、所有者 `did:bns:alice`，得到 App DID `did:bns:notes.alice`，AppId 是 `notes.alice.bns.did`。需要证明发布者身份时用 `pikg sign` 签名。以上步骤都不需要运行中的 Zone。

### 在浏览器中打开 Web 应用

从浏览器的 Desktop 打开有独立站点的应用时，电脑默认在桌面窗口里打开（`desktop`），手机默认打开独立网页（`tab`）。如果站点的 CSP `frame-ancestors` 或 `X-Frame-Options` 禁止 Desktop 嵌入，保留这些限制，在 `dapp_meta/app.json` 声明只支持独立网页。电脑和手机就都会跳过嵌入。

```json
{
  "window": { "browser_open_modes": ["tab"] }
}
```

`window.browser_open_modes` 省略时两种方式都支持。数组至少包含一种方式，不能重复，顺序不表示偏好。只列一种时，两端都使用它。如果两种都支持，可以分别指定首选方式。

- `"desktop_browser_open": "tab"` 让电脑优先打开独立网页。
- `"mobile_browser_open": "desktop"` 让手机优先使用桌面窗口。配合 `"instance": "single"`，用户可以从任务栏切回原来的页面。`mobile_header` 只控制标题栏样式。

首选方式必须在支持列表中，否则打包会失败。这些设置不影响原生客户端。使用 `browser_open_modes` 或 `desktop_browser_open` 前，请确认打包工具和目标 Zone 支持新字段，旧版本可能拒绝未知字段。

应用同时支持两种方式时，用户可以从窗口标题栏在新标签页打开站点。电脑上还可以复制启动地址。手机浏览器采用 `tab` 时，用户点按会打开新标签页，没有用户手势时在当前页继续。

两种方式都会先用有效的桌面会话为有权访问的用户建立独立的应用会话，再进入指定页面，保留路径、查询参数和 `#` 后的片段。独立网页通过 `/app-launch` 启动，复制的地址不含一次性登录凭据。应用自身的登录要求仍然有效。

应用在 Desktop 里的地址 `/app/<AppId><页面路径>` 和[通知的“打开相关页面”](app-notify.md#sourcelink-怎么写)也会先建立应用会话。直接访问应用站点、通过分享链接以访客身份访问或接受跨 Zone 邀请，仍按各自的授权流程处理。

### 安装应用

安装命令按类型不同：

| 类型 | 命令行安装 |
| --- | --- |
| `web`、`dapp` | 第一次：`buckyos app fetch <包> --plan <计划文件>`，再 `buckyos app install <包> --plan <计划文件>`；之后 `buckyos app install <新包>` 就是升级 |
| `aiws` | `buckyos app install <包>`，装进安装者的控件库 |
| `agent_skills` | `buckyos skill install <包> --agent <AgentId>` |

这些命令执行前会打印检查结果并要求确认，在脚本里执行时加全局选项 `--yes`（如 `buckyos --yes app install …`）。在 Desktop 里打开任何 `.pikg` 都会进入系统统一的安装对话框，对话框按类型进入各自的确认页。`buckyos app install` 遇到 `agent_skills` 包会拒绝（`SKILLS_NOT_AN_APP`），要用 `buckyos skill install`。

## AiWorkspace 扩展

AiWorkspace（AI 工作区）是人和 Agent 一起编辑的结构化工作区，由画布、数据表、富文本等组成。扩展包给它增加控件和模板。

适合做什么：针对某类数据的展示和编辑方式，例如 KPI 卡片、看板、特定格式的表单；或者一整套工作区模板。控件做好以后，人在画布上插入它，Agent 也能用 `buckyos aiws place` 把它放上画布、用 `aiws` 命令读写它绑定的数据。

运行在哪里：控件有三种。

- `declarative`：一份 JSON 声明，由宿主解释，不含代码。
- `composite`：把已有的控件组合成一个面板，不含代码。
- `html`：自己的 HTML 和脚本。它在 AiWorkspace 页面里的同源 iframe 中运行，通过宿主提供的 `window.aiws` 接口读写工作区。iframe 只用来隔离样式和崩溃，不是安全边界，所以带 `html` 控件的包按“在受限环境里执行代码”评估风险。

能用到什么：工作区的数据（表格、富文本、文件和媒体）、绑定、事件，以及工作区的权限、锁和撤销，所有写入都经过工作区的服务。包没有自己的服务端进程。

装到哪里：每个用户有一个 AiWorkspace 库，Agent 使用它主人的库。整包上限 256 MiB。控件从库引入某个工作区后，那个工作区里有它的一份定义；库里的包升级以后，工作区里已经引入的定义再用 `buckyos aiws ext-upgrade` 升级，已有实例的设置和内容保留。

开发和打包：

```bash
npx buckyos pikg init . --kind aiws-controls --owner did:bns:alice --source ./aiws   # 生成一个 declarative 控件的骨架；加 --composite 生成组合控件
npx buckyos aiws build ./aiws/controls/<控件目录> --workspace <ws_id>   # 构建进一个工作区，画布上的实例立刻更新
npx buckyos aiws ext-export <定义 id> --workspace <ws_id> --out ./pack --name <名字> --version <版本> --owner did:bns:alice --pikg
```

开发时控件先构建进自己的工作区，改完源码再构建一次；`--watch` 只用于 Zone 里的源码目录，本地目录不支持。打包从工作区导出：`ext-export --pikg` 把工作区里已构建的版本连同依赖打成 `.pikg`。通用的 `pikg build`、`pikg pack` 只检查控件摘要，只适用于 `pikg init` 生成后没动过的骨架或 `ext-export` 导出的 bundle；在源码目录里构建过（目录里留下 `.aiws-build.json`）或改过源码之后，它会失败。

装包由 Zone 管理员完成，用上表的 `buckyos app install`；`buckyos aiws library install` 也能装，但只接受管理员用命令行自己登录得到的会话。只在自己的几个工作区之间复用时，导出时加 `--install` 直接存进自己的控件库，不需要管理员。

详见 [AiWorkspace 扩展](app-aiws-extension.md)。要做整套工作区模板，见[开发工作区模板](app-aiws-template.md)。

## 静态网页应用

只有前端文件（HTML、JavaScript、CSS、图片）的应用，没有后端进程。

适合做什么：工具类页面、编辑器、查看器，以及把数据存在系统服务里的前端应用。

运行在哪里：用户的浏览器。安装后，node-daemon 把文件展开到节点上，网关在应用的子域名下直接提供这些文件。应用不允许访客时，网关在请求到达之前检查登录，未登录的用户先被带到 Zone 的登录页。没有容器运行时的版本也支持这种应用。

能用到什么：页面用 SDK 登录（跳转到 Zone 的登录页，再回到应用），然后调用系统服务。系统服务挂在 `/kapi/<服务名>` 下，和页面同源，不需要处理跨域。服务按“哪个应用、哪个用户”检查权限；需要用户数据的，在 `app.json` 的 `permissions` 里声明。

开发和打包：

```bash
npm run build                                 # 用你习惯的前端工具构建到 ./web/dist
npx buckyos pikg init . --kind static-web --owner did:bns:alice --source ./web/dist
npx buckyos pikg build && npx buckyos pikg pack
```

详见 [静态网页应用](app-static-web.md)。

## 脚本应用

你交付 TypeScript（或 Python）源码，系统提供运行时、启动进程、在进程退出后重新拉起。

适合做什么：需要服务端逻辑、但不值得维护一个镜像的应用，例如处理表单、对接外部服务的回调、定时整理数据。

运行在哪里：由节点决定，开发者不选。

- 节点有容器运行时（通常情况）：在系统的 Worker 镜像里运行，每个应用实例一个容器。TypeScript 和 JavaScript 用 Deno 运行，也支持 Python。
- 节点没有容器运行时，例如 BuckyOS Desktop Lite（产品版本 `lite`）：用节点自带的 Deno 直接运行，只支持 TypeScript 和 JavaScript，进程权限收紧到应用自己的目录。除了产品预装的脚本应用，Lite 版只接受用户自己的脚本应用（AppDoc 的所有者就是为其安装的用户）。

所以入口用 `.ts`，应用在两种节点上都能运行。

能用到什么：自己的进程和端口（监听环境变量 `BUCKYOS_SERVICE_PORT` 给出的端口），跨版本保留的数据目录 `BUCKYOS_DATA_DIR`，以及 node-daemon 注入的身份 `BUCKYOS_APP_TOKEN`：SDK 用它向 verify-hub 换取会话，再通过所在节点的网关调用系统服务。对外入口是应用的子域名，在 `app.json` 的 `service_config_tips.service_endpoints` 里声明。

开发和打包：

```bash
npx buckyos pikg init . --kind script --owner did:bns:alice --source ./app
# 在 dapp_meta/app.json 里声明 service_endpoints（生成的是空的），然后：
npx buckyos pikg build && npx buckyos pikg pack
```

详见 [脚本应用](app-script-host.md)。

## 移植已有应用

把已有的服务端程序做成 Docker 镜像，打进 `.pikg`。

适合做什么：已经有成熟服务端的开源项目或自研服务；用 Go、Rust、Java 等语言写的程序；依赖特定系统库的程序。

运行在哪里：节点上的 Docker 容器。包里按架构带镜像：`amd64_docker_image`（x86_64）或 `aarch64_docker_image`（ARM64），可以都带。只能装到有容器运行时的节点上；没有容器运行时的版本拒绝这类应用。

能用到什么：容器里有 `BUCKYOS_APP_TOKEN`、`BUCKYOS_DATA_DIR`、`BUCKYOS_HOST_GATEWAY` 等环境变量（见[Runtime](runtime.md#环境变量协议)），应用的数据目录挂进容器。和脚本应用不同，容器里没有 `BUCKYOS_SERVICE_PORT`：程序监听 `app.json` 里声明的 `inner_port`。程序可以用 SDK（Node.js）调用系统服务，也可以直接发 HTTP 请求：系统服务之间的 RPC 协议 kRPC 是 HTTP 上的 JSON。不调用系统服务的程序也能运行，只是用不上 Zone 的账号和数据。

开发和打包：

```bash
docker build -t myapp:1.0 .
npx buckyos pikg init . --kind docker --owner did:bns:alice --source myapp:1.0   # 从本地镜像读出架构
npx buckyos pikg build && npx buckyos pikg pack                                    # build 时导出镜像
```

详见 [移植已有应用](app-port-existing.md)。

## 自托管群扩展

自托管群是由群主的 Zone 托管的群。应用可以给这样的群加上业务能力。这不是一种单独的包类型：你写一个普通的应用，装在群主的 Zone 上，再通过消息中心（`msg-center`）的群接口把它写进群配置。

适合做什么：客服、社区、课程这类业务，按需要组合下面几种方式。

- 群配置：建群时一次写好模板、规则、公告、限额（`group.create`），之后按版本修改（`group.apply_config`）。
- 面板：在 MessageHub 的群会话详情里以 iframe 显示应用的页面。地址必须是 https，并且在群主 Zone 的应用子域名下；一个群最多 8 个面板。
- 业务 Hook：有人入群、发言、读消息时，群主 Zone 回调应用的 HTTP 服务，由应用决定放行或拒绝。请求用 HMAC-SHA256 签名，Rust 侧可以用 `buckyos_api::verify_group_hook_signature` 校验。
- 自定义客户端：应用自己的页面用 `group.*` 接口和 `msg.post_send` 收发群消息，也可以限定这个群只能通过它访问。
- 代客户登录：应用后台为自己的外部客户签发登录凭据，把他们带进指定的群会话。

运行在哪里：只用配置和面板的，静态网页应用就够；用业务 Hook 或代客户登录的，需要服务端进程，用脚本应用或 Docker 应用。

开发和打包：按所选的应用形式打包和安装，再调用群接口写入配置。仓库里的 `test/test_msg_center/group_ext_sample/` 每种扩展有一个最小示例。

详见 [自托管群扩展](app-self-host-group.md)。

## Skills

skill 是 Agent 完成一类事的纯文本手册：一个 `SKILL.md`，加上可选的 `references/` 目录。Agent 在需要时读取它，照着做。

适合做什么：教 Agent 使用你的应用、某组命令或某个流程。skill 本身不带命令和安装脚本：它用到的命令要么是系统标准的，要么来自扩展工具包，在 front matter 的 `commands` 里列出名字。

运行在哪里：不运行。包里按用途分三个目录：`cmd_skills/`（日常工作和对话里用的）、`plan_skills/`、`goal_skills/`，每个 skill 一个子目录。安装只做检查和复制，什么都不执行；带 `tools/` 目录或非 UTF-8 文件的包会被拒绝。已经创建的会话继续用它创建时的手册，新会话才用到新装的 skill。

装到哪里：单个 Agent。包上限 64 MiB。

开发和打包：

```bash
npx buckyos pikg init . --kind agent-skills --owner did:bns:alice --source ./skills   # 生成 skills/cmd_skills/<名字>/SKILL.md
npx buckyos pikg build && npx buckyos pikg pack
npx buckyos skill install dapp_dist/<名字>-<版本>.pikg --agent <AgentId>
```

开发时也可以直接安装目录：`buckyos skill install ./skills --agent <AgentId>`，这只允许 Agent 的主人做。安装先列出计划再要求确认，非交互运行时加 `--yes`。

详见 [Skills](app-skills.md)。

## 其他包类型

下面几种也是 `.pikg` 或 PIKG 体系里的类型，但不是第三方应用开发的常见起点：

- Agent 模板（`agent`，`--kind agent`）：创建 Agent 时用的根文件系统模板，包含 `agent.toml`、提示词、behaviors 和 skill，例如系统内置的 Jarvis。
- 扩展工具（`ext_tools`，`--kind ext-tools`）：装到 Zone 每个节点上的命令行工具包，供 Agent 和系统服务使用，用 `buckyos ext-tools` 导入和启用。
- 本地模型（`model`，`--kind model`）：一个模型的一个量化档，作为 App 安装、由调度器绑到一个节点。它没有 `.pikg`，权重放在下载服务上按引用获取。

## 对应实现

- buckyos-websdk `cli/modules/pikg.ts`：`buckyos pikg` 命令，`--kind` 与包类型、子包的对应
- buckyos-websdk `cli/modules/app.ts`：`buckyos app` 命令，按包类型分流
- buckyos-websdk `cli/modules/aiws.ts`、`src/aiws_ext.ts`：`buckyos aiws` 的扩展控件命令和打包检查
- buckyos-websdk `cli/modules/skill.ts`：`buckyos skill` 命令
- `src/kernel/buckyos-api/src/app_doc.rs`：AppDoc、`service_config_tips`、`service_endpoints`
- `src/frame/desktop/src/app/windowDeclaration.ts` 和 buckyos-websdk `src/open_app.ts` 负责窗口声明和打开方式选择
- `src/frame/desktop/src/desktop/DesktopRoute.tsx`、`src/frame/desktop/src/app/standalone/host.ts` 负责浏览器启动
- `src/kernel/buckyos-api/src/pikg_trust.rs`：版本规则、安全等级、内容类别、风险等级
- `src/kernel/buckyos-api/src/product.rs`、`src/product/`：产品版本和准入规则（Lite 版）
- `src/kernel/scheduler/src/app.rs`：脚本应用在容器里还是原生运行（`app_run_mode`）
- `src/kernel/scheduler/src/system_config_agent.rs`：静态网页应用的网关路由（`build_static_web_app_host_entry`）
- `src/kernel/node_daemon/src/app_loader.rs`：各类应用的运行方式和注入的环境变量
- `publish/aios/entrypoint.sh`：Worker 镜像里脚本应用的入口选择和语言判断
- `src/frame/control_panel/src/app_install_frontdoor.rs`：安装前门、谁能安装、sudo 与命令行会话
- `src/frame/desktop/src/sysdlg/app_installer/`：系统统一的安装对话框
- `src/frame/aiworkspace/`、`src/frame/desktop/src/app/aiworkspace/ui/extensions/htmlRuntime.ts`：AiWorkspace 的扩展库和 HTML 控件宿主
- `src/frame/msg_center/src/group_types.rs`：群配置、面板、业务 Hook 声明的校验
- `src/kernel/buckyos-api/src/group_hook.rs`：群钩子签名
- `test/test_msg_center/group_ext_sample/`：自托管群扩展示例
- `src/frame/lib_opendan/src/skills.rs`：skill 包的布局检查、安装计划、安装与删除
- `src/frame/opendan/src/skill_packages.rs`：Agent 服务从 Zone 读取 skill 包、安装权限

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [PIKG 类型登记表](../../design/pikg/types.md)
- [PIKG 容器格式](../../design/pikg/format.md)
- [OpenDAN Agent 开发指南](../../design/sdk/OpenDAN_Agent_Dev_Guide.md)
- [第三方应用开发：从 HTTP Server 到本地 DV 测试](../../design/sdk/app-dev-quickstart.md)
- [App 包配置](../../design/sdk/app-package-config.md)
- [扩展 self-host group](../../design/sdk/扩展self-host-group.md)
