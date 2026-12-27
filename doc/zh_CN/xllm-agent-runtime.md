# xllm：Agent Runtime

这篇讲 BuckyOS 怎样把一个 Agent 跑起来：Agent 的进程从哪里来、它的数据放在哪里、会话怎样被驱动、Behavior 怎样切换、命令在哪台机器上执行，以及 Agent 怎样调用 Zone 里的系统服务。读者是想理解或修改 Agent 运行机制的贡献者，以及要为 Agent 写模板、写工具的开发者。会话（Agent Session）的状态、Turn、输入、控制和恢复在 [Agent Session：AI OS 里的进程](agent-session.md) 里讲；一次模型调用内部的事情在 [xllm：LLM Context](xllm-llm-context.md) 里讲。

## 分层

Agent 的运行时从下到上分四层，每层只做自己的事：

| 层 | 位置 | 做什么 |
| --- | --- | --- |
| LLM Context | `src/frame/llm_context/` | 一次有界的推理循环：推理、派发工具、挂起与恢复 |
| Runtime 层 | `src/frame/agent_tool/` | 工具和执行环境：`shell` 与文件工具在哪台机器上执行、长任务、xllm 的 run 记录 |
| 会话层 | `src/frame/lib_opendan/`（包名 `libopendan`） | 会话的输入、Turn、状态提交、Behavior 切换、子会话、Agent State（Agent 的状态文件与服务） |
| Loader | `src/frame/opendan/` | 常驻进程：托管一个 Agent 的全部会话，对外提供服务 |

```mermaid
flowchart TD
    MC["msg-center / kevent / TaskMgr"] --> L["opendan：Agent Loader"]
    L --> S["libopendan：Supervisor 与会话驱动"]
    S --> X["xllm：宿主装配的 run"]
    X --> C["llm_context：推理循环"]
    C --> T["agent_tool：工具派发"]
    T --> R["执行环境：私有环境 / 节点"]
    X --> A["AICC"]
```

一条贯穿的原则是：Loader 里没有提示词，没有针对某个 Behavior 名字的特判，不解析模型输出，也不直接改写会话状态。所有和“Agent 怎么想”有关的内容都在 Agent 的模板里（提示词、Behavior、手册），会话层只负责按配置推进。这样换一个模板就是换一个 Agent，不需要改代码。

## OpenDAN Loader：一个进程托管一个 Agent

OpenDAN 是 BuckyOS 的 Agent 运行时基础设施，`opendan` 是它的 Loader 程序。一个 `opendan` 进程只托管一个 Agent。

### Agent 是一个 App

系统不预建 Agent。用户通过“创建 Agent”向导为自己创建 Agent（从 Desktop 的“My Agent”入口，或“用户与 Agent”页面的“添加 Agent”按钮打开），control-panel 用一个 Agent 模板为它构造一个独立的 App：

- AppId 等于 AgentId（如 `jarvis.test.buckyos.io`），应用实例 ID 是 `<agent_id>@<owner>`；
- Agent 有自己的 DID，通过 `AgentSpec` 绑定到这个应用实例，Agent 身份不等于 App 身份；
- 模板是一个分类为 `agent` 的 PIKG 包（PIKG 是 BuckyOS 的包格式），带一个 `agent` 子包（Agent 的配置、提示词、Behavior 和手册），也可以带 `agent_skills` 子包（随模板分发的 skill）。系统内置的模板是 Jarvis（`src/apps/jarvis_agent/`）。

Agent 在 system-config 里的记录在 `users/<owner>/agents/<agent_id>/` 下：`spec`（绑定和 Agent 文档）、`settings`（主人的设置：角色补充、执行环境、群聊开关等）、`profile`（资料卡）、`info`（Loader 加载成功后写入，control-panel 据此判断 Agent 已就绪），以及 `key`（Agent 的私钥，只由 control-panel 读取、用来替 Agent 签名，Agent 自己的进程读不到）。

### 在哪里运行

调度器像对待其他 App 一样为 Agent 分配节点，node-daemon 把它启动起来。有两种运行方式：

- 容器（默认）：在 aios 镜像的容器里运行 `opendan`。容器里挂载 Agent 根目录（读写）、主人的 home 目录（按创建 Agent 时选择的权限，读写或只读）、扩展工具卷和 BuckyOS 命令行工具。
- 宿主进程：产品不启用容器（例如 Mac、Windows 上的 BuckyOS Desktop）时，Zone 主人的 Agent 如果把某个节点的本机执行环境设为默认，就以该节点上的 `bin/opendan/opendan` 进程直接运行，不用镜像。

开发时还可以用 `src/debug_jarvis.sh` 在宿主机前台运行某个已创建的 Agent，消息、AICC、kmsg 都是真实服务；或者用 `opendan --dev` 在没有 Zone 的情况下运行，输入来自本地文件队列。

### 启动时做什么

`loader.rs` 的启动顺序是：

1. 确认 Agent 根目录属于这个 Agent（见下一节）；
2. 用部署的模板包同步 Agent 根目录；
3. 写入实例角色（Agent 的名字和主人的角色补充），运行中跟随设置变化；
4. 读取并校验 `agent.toml`，配置错误时报错退出；
5. 打开 Agent State（文件实现）；
6. 构造 Supervisor 并挂上 Goal，启动浏览器模块和工作区数据源的同步任务；
7. 启动 HTTP 服务：kRPC 接口和 Agent 的 WebUI；
8. 开始托管会话，并通知主人哪些会话因上次停止而中断；
9. 启动 UI 会话的消息桥、设置监听、任务中心的取消桥等；
10. 写入 `info`。

服务端口由调度器分配，缺省 4060。Agent State 的 kRPC 接口挂在 `/kapi/opendan`，同时挂在 `/kapi/<agent_id>`，供 Desktop 经 ZoneGateway 访问；WebUI 经同源的 `/api/opendan` 访问。调用方要带 verify-hub 签发的会话令牌，主体必须是这个 Agent 的主人或 Zone 的 root；以应用或 Agent 身份来的调用（例如主人的另一个 Agent），再按方法逐个授权。唯一的例外是 AiWorkspace 服务：它可以调用 `sync.run`、`sync.get`，运行工作区数据源背后的同步程序。

### 它托管什么

- UI 会话：Loader 从 msg-center 接收消息，按 `agent.toml` 里 `[[loader.ui]]` 的规则建立和用户（`msg.chat`，每个对话方一个会话）或群（`msg.group`，每个群一个会话）的会话。只有主人的消息会进入会话，别人的消息只标记已读，不调用模型、不回复。群聊里只有满足主人设置的触发条件（默认是主人的 @）才开一轮。
- 工作会话和计划会话：由其他会话创建，Loader 负责托管和推进。
- Goal：Agent 的长期目标，Loader 按 Goal 列表为每个 Goal 建立 Goal 会话，按时间表送来运行机会。
- 每个 Turn 在 TaskMgr 里对应一个任务（`opendan.agent_turn/v1`），主人可以在任务中心看到 Agent 在做什么，也可以从那里取消。
- 会话产出的文件以命名对象存进 NamedStore，绑定到这个 Agent 的 `artifacts` 应用对象桶。

## Agent 根目录与模板

每个 Agent 有一个根目录（AgentRoot，也叫 AgentRootFS），保存它的全部持久状态。位置是：

```text
$BUCKYOS_ROOT/data/home/<owner>/agents/<agent_id>/
```

容器里也挂在同一个路径。主要内容：

| 路径 | 内容 |
| --- | --- |
| `agent.toml` | Agent 的配置：模型、Loader、各类会话的模板 |
| `role.md`、`self.md` | 身份文字，进入每个会话 system 的开头 |
| `behaviors/` | Behavior 配置（`<name>.toml`）和共用片段（`.inc`） |
| `cmd_skills/`、`plan_skills/`、`goal_skills/` | 三种 skill 手册，见 [xllm：cmd_skills](xllm-cmd-skills.md) |
| `skills_drafts/` | Agent 写出、等主人安装的 skill 草稿 |
| `goal_checks/`、`goal_jobs/` | Goal 的检查脚本和作业 |
| `tools/` | Agent 自己写的工具 |
| `memory/` | 记忆 |
| `sessions/` | 每个会话一个目录：配置、状态、工作日志、xllm 的 run |
| `state/` | Agent State：会话登记表、执行环境登记、工作区登记、Goal 等 |
| `.meta/` | 身份文件、模板同步清单、角色补充等元数据 |

### 身份

`.meta/identity.json` 记着这个目录属于哪个 Agent（DID 和 Agent 文档的对象 ID）。如果记录的是另一个 Agent，或者是同名 Agent 被删除后重建的，旧目录整体移到 `agents/.archived/<agent_id>-<时间戳>`，再从空目录开始，新 Agent 不继承任何数据。

### 模板同步

模板（如 Jarvis）的 `agent` 子包就是一份初始的 Agent 根目录：`agent.toml`、`role.md`、`self.md`、`behaviors/`、各类 skill、Goal 的检查脚本、多语言文案等。Loader 每次启动都用部署的模板包同步根目录，规则是“保留本地修改”：

- 新文件直接复制；
- Agent 或主人没改过的文件跟随模板更新；模板去掉的文件，在没改过时删除；
- 改过的文件保留，不被模板覆盖；
- `agent.toml` 按键三方合并：本地改过的键保留，其余跟随模板。

装过什么、来自哪个包，记在 `.meta/rootfs_sync.json`。`opendan rootfs-plan --agent-root <dir> --package <dir>` 以 JSON 列出一次同步会新增、更新、保留、删除哪些文件，不改动任何文件；`opendan check-package <包目录>` 按 Loader 启动时的规则检查一个模板包的 `agent.toml` 和 Behavior，通过时输出 `{"ok":true,"problems":[]}`。

这样模板升级时，Agent 自己积累的手册、主人改过的提示词都不会丢。需要注意的是，会话创建时会冻结它用到的身份文字、Behavior 和手册，模板更新只对之后新建的会话，以及重新冻结的 UI 会话生效（见 [Agent Session](agent-session.md)）。

### `agent.toml`

`agent.toml` 有几部分：

- `[llm_context]`：所有会话的基础模型配置，形式同 `.llm_context`。Jarvis 用 `provider.type = "buckyos"`、`model = "llm.chat"`，即经过 AICC 的逻辑模型。
- `[loader]`、`[[loader.ui]]`、`[loader.goals]`、`[loader.browser]`：Loader 的行为，例如空闲多久卸载会话、哪类消息建哪类会话、是否启用 Goal 和浏览器。
- `[session.<class>]`：各类会话的模板。Jarvis 定义了 `ui`、`group`、`work`、`plan_simple`、`goal` 几类，每类写默认 Behavior、默认手册、结束策略、嵌套深度等。

## 会话的驱动

会话（Agent Session）是 Agent 处理一件事的执行单元。和用户对话的 UI 会话、完成一项工作的工作会话、推进一个长期目标的 Goal 会话，都是会话，只是模板不同。Turn、输入、控制和恢复的规则见 [Agent Session：AI OS 里的进程](agent-session.md)，这里只讲运行时这一侧。

Loader 里的 Supervisor（`libopendan::host`）为每个由本进程驱动、尚未结束的会话运行一个驱动循环：取一批输入，渲染成一条 user 消息注入当前的 LLM Context run（没有就按 Behavior 配置新建一个），运行，再按 run 的结果（见 [xllm：LLM Context](xllm-llm-context.md) 的六种结果）决定关闭 Turn、切换 Behavior，还是保持 Turn 打开、等长任务和子会话的结局作为新输入回来。会话空闲超过 `idle_unload_secs` 且没有待推进的工作时被卸载，有新输入时再装载。

进程重启后，Supervisor 的第一次扫描接管所有没结束的会话。重启时正在工作的会话不自动继续，而是标为中断，Loader 通知主人，由主人决定是否 `resume`；其余的从磁盘上的状态继续。

run 因为模型服务暂时不可用（可重试的错误）停下时，会话层保留这个 run，退避后再推理：间隔从 30 秒开始加倍，最长 10 分钟，连续最多 6 次、累计最多 30 分钟，之后以 `provider_unavailable` 失败（`runner/retry.rs`）。

### Behavior

Behavior 是决定会话在某个阶段怎样推理的配置，写在 `behaviors/<name>.toml` 里：用哪种循环、system 和输入模板、可用的工具、预算、模型、回复格式。Jarvis 的 UI 会话默认用 `chat_route`，工作会话默认用 `plan_simple`（拆成 TodoList，每个 Todo 在自己的工作会话里执行），简单的一次性工作用 `work_simple`，Goal 会话用 `goal`。

一个 Behavior 可以把会话交给另一个 Behavior，方式由目标 Behavior 的 `[entry] mode` 决定：

| 方式 | 目标拥有什么 | 结束后 |
| --- | --- | --- |
| `switch_context` | 自己的 context：自己的 system、工具、模型和历史 | 不自动返回，要回去须再交接 |
| `create_sub_context` | 新的子 context，只带入调用方选择继承的历史 | 结果交回调用方 |
| `fork` | 调用方 context 的分支：相同的 system、工具和到分叉点为止的完整历史 | 结果交回调用方 |

`fork` 的好处是前缀和调用方完全相同，Provider 的前缀缓存继续有效。Jarvis 的 `analyze_intent` 就是一个 `fork` 目标：它用 `[tool]` 把自己声明为调用方模型能看到的一个函数 `try_analyze_user_intent`，UI 会话调用它时，在一个分支里分析用户意图、创建工作会话或 Goal，然后把结果交回对话。子 context 还可以再调子 context，最深由 `max_process_depth` 限制。

这几种切换都发生在同一个会话、同一个 Turn 里，不隔离文件系统和会话状态。需要并行或独立生命周期的工作，用子会话：父会话创建子会话，子会话的结局作为事件回到父会话。

会话创建时会冻结它可能用到的所有 Behavior（入口 Behavior 和它 `next` 里列出的闭包），之后 Agent 根目录里的修改不影响这个会话；UI 会话在历史压缩或长时间闲置后会重新冻结一次。

### 工具执行

模型请求的工具由会话层的工具管理器派发。工具分两类：

- 宿主工具：在 Loader 进程内执行，例如提交阶段或最终报告的 `report`、以 Behavior 声明的函数和 `call_behavior`。
- 执行环境里的工具：`shell` 和文件读写工具，在会话的执行环境里执行（下一节）。Agent 办事主要靠 `shell` 运行命令。

## 执行环境

“Agent 在哪里运行”和“命令在哪里执行”是两件事。前者是 Agent Service（Loader 进程）的位置，后者是会话的执行环境（runtime）：`shell` 在哪台机器上运行、默认工作目录在哪里。

### 私有执行环境与节点

每个 Agent 都有一个私有执行环境，ID 是 `private`：就是 Agent Service 自己所在的环境，在容器里就是那个 aios 容器，以宿主进程运行时就是宿主。它总是存在、总是可用。

除此以外，主人可以在执行环境目录里把自己的设备开放给 Agent：节点通过 Node Executor（节点上的命令执行服务）接入，`host` 指主人的桌面节点。Agent 用 `agent-session runtime list` 可以看到自己能用的执行环境。

会话创建时选定执行环境并冻结，之后不换：

1. 创建时显式给了 `--runtime`，用它；
2. 否则，子会话继承父会话的执行环境（UI 会话不继承）；
3. 否则，用私有执行环境。

和用户对话的 UI 会话因此总在私有执行环境里：所有 `agent-session` 命令和 skill 的命令都在那里。要在主人电脑上做事，可以创建一个 `--runtime` 指向它的工作会话，也可以在私有环境里用 `agent-session run --runtime <id> --cwd <目录> -- <命令>` 执行单条命令、用 `agent-session copy` 在两边复制文件；命令执行到一半断网不会中断它，`run` 自己重连，结束后照常返回退出码和输出（默认限时 120 秒，`--timeout` 最多给到 1800 秒）；断网停下的复制，在同一个会话里再执行一次同样的命令就接着传。

工作区（workspace）是项目文件所在的位置，它有自己的执行环境和目录，和会话的执行环境分开选择。绑定工作区不改变会话的默认工作目录：默认工作目录总是会话自己的工作目录。

### 命令在用的时候才判断

系统不事先检查执行环境里有哪些命令，也不按这个挑选手册。命令来自 BuckyOS 的标准命令（下一节，每个执行环境都有）、扩展工具包，或者主人在节点上自己装的软件。用的时候：

- 命令在：照常运行。
- 扩展工具包装了，但命令要用的在线项还没下载到这个节点：命令请求节点下载并等待，期间输出进度，下好后接着运行。对 Agent 来说，只是这次调用花的时间长。
- 下载失败：命令如实报告失败的是哪一项、原因是什么。
- 扩展工具包没装：shell 返回的 `command not found` 就是如实的结果。

在线项是扩展工具包声明、但不随包分发的大文件，例如 `ext-core` 的浏览器（约 200 MB）。下载只由节点的 node_daemon 做，同一节点上的同一项同时只有一个下载，几个会话一起等它。谁先用到谁请求：Zone 里任何已登录的身份（用户、Agent、服务）都可以经 control-panel 的 `ext_tools.download` 请求，不要主人密码；只能请求节点上已装的包声明过的在线项，装不了新包。`ext-core` 的 `agent-browser` 等待时每 10 秒打一行进度，失败时以退出码 3 结束并给出原因；`chromium` 启动器和 `page-render` 用同样的方式等浏览器。脚本里要做同样的事，用 `buckyos ext-tools ensure <包> <在线项>`。

失败以后，下次再用会重新下载。同一项连续失败 n 次（n ≥ 2）以后，距上次失败不到 min(2^(n−2) 分钟, 30 分钟) 的使用不再下载，直接得到上次的失败和下次重试的时间；下载成功或 node_daemon 重启后重新计数。主人在 Desktop 的“设置 › 扩展工具”或用 `buckyos ext-tools download` 提前下载，也按这条规则。

诊断时可以检查某个执行环境：

```bash
agent-session runtime check <runtime_id>                    # 在会话里检查：可达性、平台、桌面
xagent runtime check <runtime_id> --commands ffmpeg,pandoc  # 此刻有没有这些命令；加 --full 再取版本
```

`--commands` 的结果只打印出来，不保存，也不进提示词。

skill 手册唯一能声明的环境条件是平台（`platforms`）：会话所在执行环境的系统不在其中，就拿不到这篇手册，见 [xllm：cmd_skills](xllm-cmd-skills.md)。

### 两种运行方式的区别

| | 容器 | 宿主进程 |
| --- | --- | --- |
| 何时使用 | 默认 | 产品不启用容器，主人的 Agent 以某节点的本机环境为默认 |
| 私有执行环境 | aios 容器 | 宿主本身 |
| 文件访问 | 只能看到挂载进来的目录：Agent 根目录、主人 home（按权限读写或只读） | 遵循宿主的文件权限，没有只读挂载的隔离 |
| 程序 | 镜像里的 Rust 程序只有 `opendan` 一个，`xagent`、`agent_tool`、`xcall` 是指向它的链接；TypeScript 写的命令由镜像里的 Deno 运行 | 节点上 `bin/opendan/` 下的 `opendan` 等程序 |

容器不是安全边界的全部：Agent 能做什么，最终由它的身份和 Zone 的权限系统决定（下一节），见 [权限与隐私](permission-and-privacy.md)。

## Agent 怎样调用系统能力

Agent 主要通过命令行使用系统能力：模型调用 `shell`，运行 PATH 里的命令，命令再以 Agent 的身份调用 Zone 里的服务。选择命令行而不是为每个能力做一个专用工具，有几个原因：命令能在手册里教给模型，能组合，能被人在终端里同样使用和调试；用 TypeScript 写的命令源码随运行时可读，Agent 可以照着派生自己的工具。

### 标准命令

标准环境的命令清单只有一份，在 `libopendan::baseline::STANDARD_TOOLS`：宿主入口的安装用它，扩展工具包也不能提供其中的命令。按用途分：

- Agent 与会话：`agent-session`（当前会话的操作入口：会话、Goal、Todo、执行环境、工作区、skill、任务、文件复制、向用户提问）、`xagent`、`agent_tool`（含 `agent_tool xllm`）、`xcall`；
- BuckyOS 与 AICC：`buckyos`（系统、App、文件、AiWorkspace、skill 等的统一命令行）、`aicc-tool`、`ai_provider`、`ai_quota`、`ask_user`、`materialize_resource`、`resume_aicc_task` 等；
- 媒体：`llm_understand_media`，以及生成和编辑图片、音频、视频的命令（`gen_image`、`text_to_speech`、`edit_video` 等）。

标准清单以外、某类 skill 需要的命令，以扩展工具包（`app_type = ext_tools` 的 PIKG）的形式安装到节点上。

### 身份

命令以 Agent 的身份调用服务，而不是以主人的身份，也不需要主人的私钥：

- 会话层在每个会话的环境里，以及每次执行本机命令之前，续期并注入 verify-hub 签发的会话令牌（环境变量 `BUCKYOS_APPCLIENT_SESSION_TOKEN`）。续期失败时阻止执行，而不是带着过期的令牌去调用。
- `buckyos`、AICC 命令和 `agent_tool xllm` 用这个令牌登录，所以 Agent 调用模型的用量记在 Agent 名下。
- 会话的环境里还有 `OPENDAN_AGENT_DID`、`OPENDAN_SESSION_ID`、`OPENDAN_AGENT_ROOT`、`OPENDAN_RUNTIME_ID` 等变量，`agent-session` 据此知道自己属于哪个 Agent、哪个会话，并访问 Agent State。
- 节点执行环境上没有这些环境变量：会话层每次推进时把会话信息写进节点上会话工作目录的 `.opendan/session.json`，旁边的 `.opendan/session.token` 是一个由 Agent 的密钥签发、只对这个会话有效的令牌，节点上的命令据此找到 Agent 的服务。

服务端按这个身份和 Zone 的权限规则决定允许什么。创建 Agent 时可以给它主人文件的读写或只读权限；只读的 Agent 在容器里看到的主人 home 是只读挂载，经 kRPC 也只能修改自己的东西。

### 手册把命令教给模型

模型并不天然知道这些命令怎么用。每个会话冻结若干 skill 手册（`## Commands` 一节），告诉模型某类事该用哪些命令、怎样检查结果。手册只是文字，命令由标准环境或扩展工具包提供。两者的分工见 [xllm：cmd_skills](xllm-cmd-skills.md)。

## 对应实现

- `src/frame/opendan/src/main.rs`：Loader 的参数、Zone 与 `--dev` 两种形态、多入口分派
- `src/frame/opendan/src/loader.rs`：启动顺序与退出
- `src/frame/opendan/src/rootfs.rs`：Agent 根目录布局、身份、模板同步
- `src/frame/opendan/src/config.rs`：`agent.toml` 的 Loader 部分
- `src/frame/opendan/src/records.rs`：system-config 里的 Agent 记录
- `src/frame/opendan/src/ui.rs`：UI 会话与消息桥（只放行主人、群聊触发）
- `src/frame/opendan/src/tasks.rs`：Turn 与 TaskMgr 任务
- `src/frame/opendan/src/service.rs`：Agent State 的 kRPC 服务与调用方鉴权
- `src/frame/opendan/src/objects.rs`：产物存入 NamedStore 与 `artifacts` 桶
- `src/frame/lib_opendan/src/host/`：Supervisor、Goal 宿主
- `src/frame/lib_opendan/src/runner/`：会话驱动循环（`drive.rs`、`outcome.rs`、`assembler.rs`、`history.rs`、`tools.rs`、`children.rs`），可重试错误的退避（`retry.rs`）
- `src/frame/lib_opendan/src/template.rs`：会话模板（`[session.<class>]`）
- `src/frame/lib_opendan/src/protocol/behavior.rs`、`protocol/config.rs`：Behavior 配置、进入方式与继承
- `src/frame/lib_opendan/src/state/`：Agent State、Behavior 的加载与冻结
- `src/frame/lib_opendan/src/api.rs`：会话创建与执行环境冻结（`freeze_runtime`）
- `src/frame/lib_opendan/src/protocol/runtime.rs`：执行环境登记（`private`、`host`、连接方式）
- `src/frame/lib_opendan/src/runtime/`：会话的执行环境构造、绑定、环境变量与核验
- `src/frame/lib_opendan/src/baseline.rs`：标准命令清单，诊断用的命令探测（`runtime check --commands`）
- `src/frame/lib_opendan/src/session_context.rs`：会话进程的上下文与会话令牌
- `src/frame/lib_opendan/src/transfer.rs`：执行环境之间的文件复制
- `src/frame/lib_opendan/src/bin/`、`xagent_cli.rs`：`xagent` 与 `agent-session` 命令
- `src/frame/agent_tool/src/runtime/`：执行环境（native、remote_node、remote_ssh）
- `src/frame/agent_tool/src/runtime_context.rs`：会话令牌的注入
- `src/kernel/node_daemon/src/app_loader.rs`：Agent 容器与宿主进程的启动、挂载
- `src/kernel/node_daemon/src/ext_tools.rs`：扩展工具包的安装、在线项的下载与连续失败后的间隔
- `src/kernel/buckyos-api/src/ext_tools_install/ensure.rs`：用到在线项时请求下载并等待
- `src/frame/control_panel/src/ext_tools_mgr.rs`：`ext_tools.download`（请求下载在线项）
- `src/frame/opendan/src/browser/download.rs`：浏览器第一次用时的下载
- `publish/exttool/ext-core/`：`agent-browser`、`chromium` 启动器与 `page-render` 等浏览器下载
- `buckyos-websdk` 仓库的 `cli/modules/ext_tools.ts`：`buckyos ext-tools ensure`、`download`
- `src/frame/control_panel/src/agent_mgr.rs`、`agent_signing.rs`：创建 Agent、Agent 记录与替 Agent 签名
- `build_aios`：aios 镜像的构建，`opendan` 与命令链接
- `src/kernel/scheduler/src/app.rs`、`src/kernel/buckyos-api/src/app_schema.rs`：Agent 的运行方式（`agent_run_mode`、`native_agent_node`）
- `src/apps/jarvis_agent/`：内置 Agent 模板 Jarvis
- `src/debug_jarvis.sh`：在宿主机前台调试 Agent

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [AgentRuntime 设计](<../../design/llm_context/AgentRuntime 设计.md>)
- [OpenDAN Agent Session Runtime](<../../design/opendan/OpenDAN Agent-Session-Runtime.md>)
- [new opendan agent runtime](../../design/opendan/NewOpenDANRuntime.md)
- [Agent RootFS](<../../design/opendan/Agent RootFS.md>)
- [快速了解基于 LLM Context 的 Agent Loop](../../design/llm_context/readme.md)
