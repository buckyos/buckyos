# OpenDAN Agent Session Runtime

本文说明 OpenDAN Session 在执行端能用哪些命令、它们从哪里来，以及系统什么时候判断一个命令在不在。内容依据 2026-12-10 的仓库实现；命令清单以源码和对应安装版本为准。

2026-12-10 起去掉了环境基线（`standard` / `extended`）和用 skill 前的工具检查（[用 skill 前不检查工具 TODO](../../notepads/opendan-skill-tools-no-precheck-todo.md)）：Agent 能看到的手册就可以用，命令在不在、在线项有没有下好，都在用的时候才知道。

## 1. 命令从哪里来

Session 在执行端能用的命令分三层（owner 2026-11-05 定），另外还有机器自带的：

```text
核心层     = Agent 标准命令 + Agent/Session 上下文 + BuckyOS 服务调用，随系统发布（§2）
扩展层     = Zone 启用、各节点安装的扩展包提供的命令（§3.1）；包里的在线项第一次用时下载（§3.3）
Agent 自装 = <agent_root>/tools 里 Agent 自己装的工具
机器自带   = 执行端 PATH 上本来就有的命令
```

- **用的时候才判断。** 系统不声明、不登记、不自动探测某个 runtime 有哪些命令；冻结手册、派发 Work、组装提示词时也不按命令做任何匹配。命令在，照常运行；是扩展包的命令、它要的在线项还没下好时，命令自己请求下载并等待（§3.3）；命令不在，shell 返回的 `command not found` 就是如实的结果。
- **手册只有一个静态声明：`platforms`**（§4）。不鼓励平台相关的手册，官方手册都不声明。
- `connector`（`native` 私有 runtime、`node_executor` 节点或 daemon 设备、`ssh`）说明执行位置；`platform` 说明操作系统、架构和 shell。扩展包不会让 Windows 自动具备 Linux 命令或脚本语法。
- Workspace 说明材料和项目文件所在的 runtime 与目录，不决定 Session 用什么命令。只用来存放 Workspace 的机器不必安装完整 Agent 工具集。
- 一个 Session 创建时冻结自己的工作 runtime 和平台。chat（UI）Session 恒为私有 runtime；其它 Session 的选择顺序为显式 `--runtime`、继承父 Session、私有 runtime（owner 的默认 runtime 不参与，它只说明 owner 的机器在哪，见 [runtime 工作模型 TODO](../../notepads/opendan-agent-runtime-lifecycle-todo.md) §0.3）；修改默认 runtime 不会自动改变已有 Session。

容器里的私有 runtime、原生运行的私有 runtime 和节点 runtime 在这一点上没有区别：扩展包装在每个节点的 `$BUCKYOS_ROOT/tools/`（容器经 `buckyos-tools` 卷看到同一份，§3.1），装了哪些由 Zone 的期望状态和节点的安装记录说明，不由 runtime 声明。旧数据里的 `baseline` 字段照旧能读，读入后忽略（§5.3）。

## 2. 核心层（标准命令）

### 2.1 执行和运行依赖

核心层应能在 Session 的实际执行端完成以下工作；控制侧机器安装了工具，不能替代执行端的准备。

| 项目 | 要求 |
| --- | --- |
| 命令执行 | 有可用的 shell，正确传递参数、stdin、stdout、stderr 与退出码。当前 Node Executor 在 Unix 默认使用 Bash，在 Windows 优先使用 `pwsh.exe`，否则使用 Windows PowerShell。命令应按目标 shell 的语法书写。 |
| 命令发现 | §2.2 的产品命令在 Session 的执行环境中可发现、可启动；Windows 可使用对应 `.exe` 等平台入口。不能只在用户交互终端的 PATH 中可见。 |
| 工作目录 | 有可读写的 Session 工作目录，作为默认 cwd 和产物位置。绑定 Workspace 不会改变默认 cwd；跨 runtime 的文件通过 `agent-session copy` 交接。 |
| Session 上下文 | `agent-session` 等命令能确定所属 Agent、Session 和调用上下文，访问对应的 AgentService。远端执行不要求能直接读取控制侧 AgentRoot。 |
| BuckyOS 身份 | `buckyos`、AICC 命令和 `agent_tool xllm` 能取得该 Agent 的服务调用身份，并连接目标 Zone 的服务。具体操作仍受身份权限约束。 |
| TS 工具运行依赖 | 安装匹配的 buckyos-agent 源码、`deno.json`、BuckyOS Tool/SDK 与 Deno 运行时，使 AICC 命令及 `buckyos` 启动链完整。只创建命令链接不够。 |
| 长任务 | 执行器能返回任务状态和结果，按其能力提供查询、等待与取消；恢复时继续使用原来的 runtime。核心层不要求安装 tmux，也不保证两次 shell 调用之间保留 `cd` 或临时环境变量。 |

Deno 是当前标准 TS 工具的运行依赖，但 `deno` 这个命令名不在标准命令清单中：host 可以由 launcher 使用 Tool 自带 Deno 的绝对路径。`python3`、`node`、`git`、`jq`、`ffmpeg` 等不属于核心层，来自扩展包或机器自带（§3）。

### 2.2 标准命令清单

唯一的机器可读清单是 [`libopendan::baseline::STANDARD_TOOLS`](../../src/frame/lib_opendan/src/baseline.rs)（文件名是历史名字，里面已没有基线检查）。host 入口安装（`install_entries`）用这份清单；扩展包不能提供其中的命令（`EXT_TOOLS_RESERVED_COMMANDS` 照它）；Skills 页据它判断手册 `commands:` 里哪些不用列出（§4.3）。

以下按用途列全当前清单的 28 个入口。其中 `ai_provider_test` 是当前实现误收的测试入口，情况见 §2.3；其余 27 个为产品命令。命令参数以安装版本的 `--help` 为准。

#### Agent 与 Session

| 命令 | 用途 |
| --- | --- |
| `agent_tool` | Agent 通用工具入口；其中 `agent_tool xllm` 推进 LLM context。核心层提供的是 `agent_tool` 可执行入口，没有名为 `xllm` 的独立命令。 |
| `agent-session` | 当前 Session 的操作入口，包括 Session/Goal/Todo、runtime、Workspace、skill、task 和文件复制等操作；具体操作受上下文和权限限制。 |
| `xagent` | Session 创建、驱动、查询及 Agent State 命令行入口；`runtime check <id> --commands …` 可以诊断某个 runtime 上的命令（§5.2）。 |
| `llm_understand_media` | 通过模型理解图片、音频、视频等材料。 |

#### BuckyOS 与 AICC 服务

| 命令 | 用途 |
| --- | --- |
| `buckyos` | BuckyOS 系统、App、文件、AIWorkspace、Agent/skill 等 CLI 能力的统一入口。 |
| `aicc-tool` | AICC 配方命令的统一分派入口，如 `aicc-tool gen_image …`；可分派项以其 `--help` 为准。 |
| `ai_provider` | 查询 provider、模型清单及模型健康状态；子命令包括 `list`、`models`、`health`。 |
| `ai_quota` | 查询影响当前身份或指定 App 的 AI 配额。 |
| `materialize_resource` | 将对象、URL 等资源保存为当前执行端的本地文件。 |
| `site` | 用户的 Spider 库与秘密花园：`init`、`status`、`match`、`config`、`source`、`try`、`sync`、`garden`、`rules`、`hs-sources`、`preview`、`upgrade`、`reading`、`visits`；契约见 [Spider Library Protocol](protocol/Personal%20Site%20Protocol.md)。 |
| `resume_aicc_task` | 查询/继续等待已有 AICC 任务并取得结果，避免重复提交生成请求。 |
| `ai_provider_test` | 当前清单中的测试入口；不是可用的产品 CLI，不应用它做 provider 健康检查，见 §2.3。 |

#### 图像

| 命令 | 用途 |
| --- | --- |
| `gen_image` | 图像生成。 |
| `edit_image` | 按指令编辑图像。 |
| `inpaint_image` | 图像局部重绘。 |
| `upscale_image` | 图像放大、增强。 |
| `remove_bg` | 移除图像背景。 |
| `ocr_image` | 通过 AICC 识别图像文字。 |
| `caption_image` | 生成图像描述。 |
| `detect_image` | 图像目标检测。 |
| `segment_image` | 图像分割。 |

#### 音频

| 命令 | 用途 |
| --- | --- |
| `text_to_speech` | 文本转语音。 |
| `speech_to_text` | 语音转文本。 |
| `gen_music` | 音乐生成。 |
| `enhance_audio` | 音频增强。 |

#### 视频

| 命令 | 用途 |
| --- | --- |
| `gen_video` | 视频生成。 |
| `edit_video` | 按指令编辑视频。 |
| `extend_video` | 请求视频延展；实际支持受 provider 能力和输入条件限制。 |
| `upscale_video` | 视频放大、增强。 |

**音视频的 AICC 命令属于核心层；本地音视频加工软件来自扩展包。** 例如 `gen_video` 在标准清单中，而 `ffmpeg`、`ffprobe` 由 `ext-core` 提供。`aigc_audio` 和 `aigc_video` 的生成步骤只用核心层命令；剪辑、合成及本地媒体检查步骤用 `ffmpeg`、`ffprobe` 或 ImageMagick，这些命令写在手册的 `commands:` 里。缺少这些加工工具不表示 Zone 没有生成模型。

命令可启动表示执行端有对应接口，不保证当前 Zone 已配置所需 provider、模型、额度和资源访问权限。模型不支持某操作、额度不足或服务暂时不可达，都应报告实际结果。

### 2.3 当前标准清单的实现注意项

当前 [`commands/ai_provider_test.ts`](../../src/tools/buckyos-agent/commands/ai_provider_test.ts) 是 `Deno.test` 测试文件，却被收入 `STANDARD_TOOLS`，镜像也会为 `commands/*.ts` 创建入口；实际 [`aicc-tool.ts`](../../src/tools/buckyos-agent/aicc-tool.ts) 的分派表不接受 `ai_provider_test`。因此存在这个入口不代表它是可用的产品命令。provider 查询应使用 `ai_provider`。

本文保留该项以便和源码清单对照，不把测试文件提升为核心层的要求。后续维护清单时，应同步修正源码枚举、打包和本文。

### 2.4 当前安装布局

| 内容 | aios 容器 | host/节点 |
| --- | --- | --- |
| Agent 核心程序 | `/opt/buckyos/bin/opendan/` 下的程序及多入口；Session helper 由 `.runtime/bin` 装配 | `$BUCKYOS_ROOT/bin/agent-tools/` 下指向 `opendan` 的多入口；节点执行器将该目录前置到 PATH |
| buckyos-agent 源码 | `/opt/buckyos/bin/opendan/buckyos-agent/` | `$BUCKYOS_ROOT/libexec/buckyos-agent/` |
| AICC 命令入口 | `/opt/buckyos/bin/agent-tools/aicc-tool` 及各命令链接 | `bin/agent-tools/` 内的同名入口，启动 buckyos-agent |
| BuckyOS Tool/SDK | 宿主只读挂载到 `/opt/buckyos/libexec/buckyos-tool/`，由容器 launcher 调用 | `$BUCKYOS_ROOT/libexec/buckyos-tool/`，系统 CLI 为 `bin/buckyos` 或 `bin/buckyos.cmd` |
| Deno | 镜像内 Deno | `$BUCKYOS_ROOT/libexec/buckyos-tool/runtime/deno`，Windows 为 `deno.exe` |
| Session 上下文 | 通过 Session 环境和 AgentRoot 访问 | libopendan 在 Session 工作目录写入 `.opendan/session.json` 与 `.opendan/session.token`，helper 经 kRPC 访问 AgentService |

标准命令应来自 `$BUCKYOS_ROOT`（或开发态程序旁）。诊断命令 `xagent runtime check <id> --commands …`（§5.2）会报出命中路径和来源：`provided_by: buckyos_root`、`dev`；用户 PATH 里同名的 `xagent` 记 `provided_by: system`，它的依赖不是钉死的那一份，应修执行端的安装。系统不在后台做这项检查。

host 入口由 `opendan install-agent-tools` 布置：Unix 使用符号链接，Windows 使用硬链接或复制。Node Executor 不依靠复制控制侧的 `OPENDAN_*` 环境来获得 Session 身份。机制见 [Agent State Protocol](<protocol/Agent State Protocol.md>) 和 [OpenDAN README](../../src/frame/opendan/README.md)。

## 3. 扩展包与在线项

### 3.1 扩展包提供的工具

扩展包（`app_type=ext_tools` 的 PIKG，格式见 [PIKG 格式 §5.1](../pikg/format.md)）由系统管理员在 Zone 级启用（`buckyos ext-tools`，Desktop“设置 > 扩展工具”），每个节点的 node_daemon 安装；安装包带的 `ext-core` 种子在每个节点上播种。包装在哪台机器上，就对那台机器上所有 Agent 生效。包的 `provides` 是系统对“哪个包提供哪个命令”的全部知识；没有包可以提供核心层的同名命令。用 daemon URL 加入的独立执行器不带扩展包。

容器通过只读卷 `buckyos-tools` 获得 `/opt/buckyos/tools/`，入口脚本将其 `bin/` 排到 PATH 最前；host 上 Node Executor 把 `$BUCKYOS_ROOT/tools/bin` 排在 `bin/agent-tools` 之前。Linux 上卷就是 `$BUCKYOS_ROOT/tools`，宿主与容器用同一份文件。

`ext-core`（[`publish/exttool/ext-core`](../../publish/exttool/ext-core)）是第一个包，五个平台各一个自包含 payload，launcher 只指 `store/` 内的文件和包的在线项，不回退 PATH。它提供 `ffmpeg ffprobe`、`magick convert identify compare`、`pdftotext pdftoppm pdfinfo`、`tesseract`、`pandoc`、`soffice`、`python3 uv`、`node npm npx deno`、`chromium agent-browser page-render`、`git curl jq tree unzip xz`。命令、来源与场景的唯一事实来源是 [paios容器需求.md §6.4](../app_service/paios容器需求.md) 表 B。FreeCAD、编译工具链、Docker、pnpm 等不在 `ext-core` 里，各自成包或由机器自备（§3.4）。

Agent 只读安装事实：`xagent runtime ext-tools status <id>` 列出某个 runtime 的工具根里装了哪些包、各有几条命令、安装检查时 smoke 的结果（来自安装记录，不是探测）。软件版本以它和实际运行端的版本输出为准。保证的是命令存在、无网络 smoke 通过，不是所有编解码器、字体、语言包都具备：`tesseract` 只带构建时保留的语言；中文字幕需要可用的中文字库；Python 项目需要自己的依赖环境（`uv` 管理，解释器落到 Agent 的缓存，见 [path_usage.md](../path_usage.md)）。Windows PowerShell 5.1 里 `curl`、`compare` 是别名，要写 `curl.cmd`、`magick compare`。

### 3.2 aios 镜像自带的软件

工作镜像只带不属于扩展包的东西（[`build_aios`](../../build_aios)）：`bash`、`rsync`（Linux 特有，不在扩展包里）、`ca-certificates`，以及核心层自己的 Deno（`/opt/buckyos/bin/opendan/deno`，标准命令和入口脚本按绝对路径用它，排在 PATH 上扩展层之后）。其它命令都来自 §3.1。

种子镜像（`paios/exttool`）另外带预热的 `uv-cache`、`deno-cache`：不能据此认定依赖已装进每个 Session 的项目环境。FreeCAD 不在默认镜像里，要用 `FREECAD_APPIMAGE_URL_*` 单独构建，之后成为 `ext-cad` 包（paios容器需求.md §6.4 表 C）。

### 3.3 在线项：第一次用时下载

扩展包可以声明在线项（清单的 `online`）：包里只写它是什么、从哪里下，节点自己从上游下载到 `$BUCKYOS_ROOT/tools/online/<id>/`，状态记在旁边的 `<id>.json`（`missing | downloading | ready | failed`），机制见 [paios容器需求.md §6.4“在线项”](../app_service/paios容器需求.md)。现在被命令依赖的在线项只有 `ext-core` 的 `chromium`（Chrome for Testing，约 200 MB，`ext-core` 1.3.0 起）：清单里 `chromium`、`page-render` 两条命令 `needs` 它，`agent-browser` 经 Agent Service 用同一个浏览器。

- **谁下载：** 只有各节点 node_daemon 的 reconciler，同一个工具根上的同一项只有一个下载。`auto` 项在包装好后自动下载一次（`chromium` 是 `auto` 项）；其余的下载都回应某个请求：control-panel 的 `ext_tools.download {id, item, node?}` 写请求键 `nodes/<node>/ext_tools_online/<item>`。
- **谁都可以请求：** 谁先用到谁请求。`ext_tools.download` 只要求调用方是这个 Zone 里已登录的身份（用户、Agent、服务），不按包的风险等级要 owner 密码；只能请求该节点已装的包声明过的在线项，请求装不了新包。
- **用的一方怎么做：** 共用原语 `ensure_online_items`（`src/kernel/buckyos-api/src/ext_tools_install/ensure.rs`；websdk 的 `buckyos ext-tools ensure` 照同样的规则）。看记录：`ready` 就用；`downloading` 就等；`missing` 或 `failed`，而且没有比记录更新的未答请求时，请求一次再等。每 2 秒看一次记录；请求 300 秒没人应答，报节点没有应答。一次使用最多请求一次，答复这个请求的下载结果就是这次使用的结果。
- **连续失败的间隔：** reconciler 在内存里按“节点 × 工具根 × 在线项”计连续失败的次数。第一次失败后，下一个请求立即重下；连续失败 n 次（n ≥ 2）后，距上次失败不足 min(2^(n−2) 分钟, 30 分钟) 的请求不下载，直接答复：记录的 `request_ms` 更新为这个请求，状态仍是 `failed`，错误后面加上 `(failed n times in a row; the node tries again after HH:MM UTC)`。下载成功后清零，node_daemon 重启也清零。手动下载同样受这条规则约束。

各个入口在浏览器还没下好时：

| 入口 | 做法 |
| --- | --- |
| `chromium`（POSIX launcher 与 Windows `.cmd`） | 调 `buckyos ext-tools ensure ext-core chromium --root <工具根>` 请求并等待，进度打到 stderr，下好后接着运行；仍然没有（下载失败，或 PATH 上没有 `buckyos`）时退出 127 并说明 |
| `page-render` | 同上；仍然没有时退出码 6 |
| `agent-browser` | Agent Service 的 `browser.ensure {request_ms?}` 请求一次后立刻返回 `download: {package, item, state, downloaded_bytes, size_bytes, request_ms}`，不在这次 RPC 里等（每次 kRPC 有 60 秒的硬超时）；客户端每 2 秒带着这次的 `request_ms` 再调，每 10 秒往 stderr 打一行进度，就绪后接着执行原来的子命令。下载失败时退出 3，消息是记录里的原因。`agent-browser status` 显示“第一次使用时下载”、下载进度或上次失败的原因，不再显示不可用 |
| workflow `media.page_to_pdf` / `media.page_snapshot` | `page-render` 在没有网络的隔离进程里运行，请求不了；它以 6 结束时，步骤自己经 control-panel 请求一次，最多等到步骤剩余时间减 120 秒，再渲染一次（[media tool baseline §3.2](../workflow/media%20tool%20baseline.md)） |
| 本地模型运行时（node_daemon） | 用同一个原语；它原来自己的 10 分钟重试间隔去掉了 |

在 Agent 这边，`shell` 工具一次调用最多等 25 秒，之后命令转成后台任务继续跑，输出尾部就是进度行，下完后命令接着执行。手动入口保留：owner 仍可在 Desktop“设置 > 扩展工具”、Agent 浏览器的下载面板，或用 `buckyos ext-tools download ext-core chromium` 提前下载。

`chromium` launcher、`page-render`、`agent-browser` 客户端的这些行为在 `ext-core` 1.3.7 起（buckyos 钉住的版本就是 `ext-manifest.json` 里的版本）。更早的 `ext-core` 没下好时只报错（`chromium` 退 127、`page-render` 退 6、`agent-browser` 退 3）。`chromium` launcher 和 `page-render` 要用到 `buckyos ext-tools ensure`，节点上的 `buckyos` CLI 没有这个子命令时，它们照旧报错退出。

只有完整构建，没有 headless shell，Playwright 的测试配置要写 `channel: 'chromium'`。浏览器下载好以后启动的 Session，环境里有 `PLAYWRIGHT_BROWSERS_PATH`（指到 `$BUCKYOS_ROOT/tools/online/chromium`）和 `PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS=1`，项目用同一版本的 `@playwright/test` 时不用下载浏览器，也不用装系统库。浏览器目录只读、只有这一个版本：项目用别的 Playwright 版本时按 `agent-browser env` 的输出设环境变量，把它自己的浏览器下到别处。版本用 `agent-browser version` 查。以 root 运行或在容器里启动 Chromium 要带 `--no-sandbox`。

### 3.4 开发与构建任务的额外要求

`ext-core` 提供脚本运行和媒体加工能力，**不含完整编译工具链**。以下工具应按项目和目标平台另行准备。

| 任务 | 通常需要的额外命令或环境 |
| --- | --- |
| Rust 开发 | `rustc`、`cargo`，目标平台链接器及项目所需系统库。 |
| C/C++ 或原生扩展 | 平台对应编译器、链接器和 SDK；项目可能要求 `cc`/`c++`、`clang`、`make`、`cmake`、`pkg-config`，Windows 项目可能要求 MSVC/Build Tools。 |
| 前端构建 | `node` 加项目指定的包管理器与依赖，例如 `npm` 或 `pnpm`；Node 存在不代表 pnpm 已安装。 |
| Python 项目 | `python3`、`uv` 或项目指定的依赖管理工具、项目虚拟环境；需要原生扩展时还需编译依赖。 |
| Docker App / 镜像 | `docker` CLI、可连接且有权限使用的 daemon，以及任务所需的构建能力。当前 Agent 容器不自带 Docker。 |
| BuckyOS 系统构建、测试、发布 | 对应源码仓库、目标平台工具链、项目依赖和具体命令要求的身份。当前 aios 不自带 BuckyOS 仓库、`cargo`、`pnpm`、`docker`。 |

具体流程见 [buckyos_app_dev](../../src/apps/jarvis_agent/agent/cmd_skills/buckyos_app_dev/SKILL.md) 和 [buckyos_dev_release](../../src/apps/jarvis_agent/agent/cmd_skills/buckyos_dev_release/SKILL.md)。需要其它机器上的能力时，为子 Work/Todo 显式选择相应 runtime；同一 Session 不因缺少一个命令而自动切换执行端。

## 4. cmd_skills 与命令

手册的 front matter 只有一个字段做静态限制，就是 `platforms`；下例没有写它，就是不限制平台：

```yaml
---
name: video_postprocess
description: 用本地工具检查和合成视频
commands: ffmpeg, ffprobe, magick
requires: ffmpeg, ffprobe and ImageMagick; use the installed platform's command syntax
---
```

- `platforms`：`linux, macos, windows` 的子集，缺省不限制。**不鼓励平台相关的手册**，只有确实只能在某个平台上工作时才写；不认识的值不匹配任何平台，范围只会变窄。它不探测任何东西，官方手册都不声明，所以平时没有开销。
- `commands`：手册依赖的、核心层以外的命令名。只用来在 Skills 页和 `skill status` 显示每条命令来自哪个扩展包（§4.3），不参与任何检查，也不用来推出安装依赖。
- `requires`：给人和 Agent 读的说明，不被解析为自动安装或逐命令校验规则。
- `baseline:` 已不是字段：旧的或第三方的手册里有这一行，读到就忽略；安装、lint、`skill revise` 都不再校验它，`platforms` 照旧校验。

skill 包经 PIKG 的包级依赖带上它要的扩展包，是另立的 [TODO](../../notepads/skill-pikg-ext-tools-deps-todo.md)（从[用前不检查工具 TODO](../../notepads/opendan-skill-tools-no-precheck-todo.md) §2.6 拆出），还没有设计和实现。现在的 skill 都随 Agent 模板分发，`ext-core` 由安装包在每个节点播种。

### 4.1 Jarvis cmd_skills

[Jarvis 的 cmd_skills 源码目录](../../src/apps/jarvis_agent/agent/cmd_skills/)当前有 19 份手册，都不声明 `platforms`。下表是各手册 `commands:` 里核心层以外的命令，现在都由 `ext-core` 提供；未写 `scope` 的是 `work`。表以源码为准，手册正文里的其它条件（provider、权限、源码仓库、工具链）见各手册。

| 手册 | scope | 扩展命令 |
| --- | --- | --- |
| `aigc_audio` | work | `ffmpeg`、`ffprobe` |
| `aigc_image` | work | `magick`、`identify`、`convert`、`deno` |
| `aigc_video` | work | `ffmpeg`、`ffprobe`、`magick` |
| `aiworkspace_run` | work | `jq` |
| `aiworkspace_sync` | work | `deno` |
| `aiworkspace_template_dev` | work | `deno`、`node` |
| `browser` | ui, work | `agent-browser`、`chromium`（`site` 是标准命令） |
| `buckyos_admin` | work | — |
| `buckyos_app_dev` | work | `node`、`npm`、`npx`、`deno`、`uv`、`python3`、`curl`、`agent-browser` |
| `buckyos_dev_release` | work | `git`、`uv`、`node`、`npm`、`npx`、`deno`、`python3`（`cargo`、`pnpm`、`docker` 没有包提供，见 §3.4） |
| `garden_build` | work | `agent-browser`、`npm`、`npx` |
| `goal_handover` | work | — |
| `opendan_agent_dev` | work | `deno`、`node` |
| `owner` | ui, work | —（`xcall` 是标准命令） |
| `reading_sources` | work | `agent-browser` |
| `share` | ui, work | — |
| `skill_authoring` | work | `ffprobe` |
| `ui_core` | ui | — |
| `xllm` | work | — |

### 4.2 冻结与派发

Session 创建时冻结手册（`state/behaviors.rs` 的 `freeze_config`），只看名字、scope 和平台：

- 不存在的手册是配置错误，创建失败；owner 关掉的手册不注入，也不留说明。对话只取 scope 含 `ui` 的手册；Work 点名 `scope: ui` 的手册时创建失败。
- 声明了 `platforms`、而 Session 冻结的 runtime 的 OS 不在其中的手册不注入，提示词里也不列出：看不到就是不能用。runtime 的平台还没探测到时不按它过滤。冻结记录的 `unavailable_cmd_skills` 只记这种手册和原因。
- 除此之外不按 runtime 做任何匹配：手册里的命令在不在，用的时候才知道（§1）。

Work / Todo 显式点名手册时（`create-worksession --cmd-skill`、`todo add --skill`、`skills.import` 建的 Work），不存在的、owner 关掉的、只用于对话的手册被拒绝（`check_named_skills`；`todo add --skill` 在添加时就拒绝这三种）。平台不符的在派发、runtime 冻结之后才知道，创建被拒，Todo 进入 `blocked` 并记下原因：

```text
`<name>` runs on <platforms>; runtime `<id>` is <os>: put this work on a runtime of one of them, or leave the manual out
```

继承来的手册在子 Session 的 runtime 上重新解析。Workspace 的 runtime 不参与。已冻结的旧会话当初因 baseline 没有注入的手册，不补注入。

### 4.3 Skills 页与 `skill status`

`skills.status`（OpenDAN WebUI 的 Skills 页、`buckyos skill status`、`agent-session skill status`）不跑探测，也没有运行时选择。每份手册显示 scope、是否被 owner 关掉、`requires`、`platforms`（声明了才有），以及 `commands:` 里每条非标准命令来自哪个扩展包、这个包是否已装：“已装”是 Zone 期望状态里启用了，或者在某个节点上是 active（只靠种子装上的 `ext-core` 没有期望记录）；没有任何包提供的命令标“无扩展包提供”。包目录来自 control-panel 的 `ext_tools.status`，Agent 连不上时只列命令、不说来自哪个包。`skills.install_plan` 同样给出每份手册的 `command_sources`，不再对某个 runtime 检查。

## 5. 运行时记录与诊断

### 5.1 runtime 记录里有什么

runtime 记录（[Agent State Protocol §10](<protocol/Agent State Protocol.md>)）只回答机器是什么、现在能不能用：`caps` 是平台（`os / arch / shell`）、桌面、`identity_mode`、`buckyos_root`；`availability` 是当前配置和最近一次检查下是否可用；`grant` 是这台 runtime 允许什么。机器上装了什么命令不进记录，也不进提示词。

`runtimes.check {runtime_id}`（`xagent runtime check <id>`、runtime 页的 Check 按钮）只探测可达性、平台、桌面和 roots，写进记录；登记、Agent Service 启动、设置变化时也调它。扩展包装在哪里看安装记录，不看探测：`xagent runtime ext-tools status <id>`（runtime 页“本机装了哪些扩展包”同样来自安装记录）、`buckyos ext-tools status`。

### 5.2 诊断某个 runtime 上的命令

要人工确认某个 runtime 上有没有某些命令时用诊断命令。结果只在返回值里，不存进记录，也不进提示词：

```sh
# 在 Session 中查看登记，重新探测可达性和平台
agent-session runtime list --available
agent-session runtime get host
agent-session runtime check host

# 另外查这几条命令在哪：路径与来源（provided_by：buckyos_root | exttools | agent | dev | system）
xagent runtime check host --commands ffmpeg,pandoc
# --full 再逐个运行取版本，退出 126 / 127 的占位入口计为缺失
xagent runtime check host --commands ffmpeg,pandoc --full

# 这个 runtime 的工具根装了哪些扩展包（安装记录）
xagent runtime ext-tools status host
```

`host` 替换为实际登记的 runtime ID。对应的 kRPC 是 `runtimes.check {runtime_id}` 与 `runtimes.check_commands {runtime_id, commands, full?}`（runtime 不可用时拒绝，先 `check`）。原来的 `xagent runtime baseline`（清单与 `--check`、`--level`、`--overlay`）、`agent-session runtime baseline --check`、`xagent runtime ext-tools check`、`xagent runtime register --baseline` 都已删去。包的 smoke 由节点安装检查时跑；要在节点上重跑，用引擎命令 `opendan ext-tools check --root <工具根> --id <包>`。

在 Session 自己的 shell 里，直接用命令本身确认，例如：

```sh
# Bash / POSIX shell
command -v ffmpeg ffprobe magick
ffmpeg -version
```

```powershell
# Windows PowerShell：ImageMagick 7 用 magick，避免误用系统的 convert.exe
Get-Command ffmpeg, ffprobe, magick -ErrorAction Stop
ffmpeg -version
```

`--version` 成功不等于完整任务可执行；正式执行前用任务所需的最小输入验证编码器、字体、插件或项目依赖。

### 5.3 旧数据里的 `baseline`

去掉 baseline 没有改任何格式能接受的写法，所以不升版本、不加转换（[用前不检查工具 TODO](../../notepads/opendan-skill-tools-no-precheck-todo.md) §2.7）：

- 运行时记录的 `caps.baseline`、`baseline_check`、`tools_check`，会话配置里冻结的 `runtime.frozen.caps.baseline` 和手册的 `missing_commands`，Todo attempt 的 `baseline`：读入后忽略，新代码不再写出。
- 拒绝未知字段的三处——节点策略 `OwnerAgentsPolicy`、执行器记录 `ExecutorProfile`、执行器 describe 的 `ExecutorRuntimeInfo`——以及 agent_tool 的 `RuntimeConfig`，结构里留着 `baseline`：照旧接受，不再写出，也不用来判断。
- kRPC `node.owner_agents_set` 照旧接受 `baseline` 参数，忽略它；Desktop 设置里“声明的环境”下拉已去掉。
- `AgentSettings.runtimes[id]` 只有 `{enabled, target}`：节点 runtime 的 `baseline` 早已不在 Agent 设置里，`runtimes.settings_set` 也没有这个参数。

## 6. 维护与相关文档

标准命令变化时，同步更新 `STANDARD_TOOLS`、命令分派、镜像/host 打包和本文 §2。扩展工具变化时，同步更新扩展包的 `ext-manifest.json`（`provides`、`online`）、[paios容器需求.md §6.4](../app_service/paios容器需求.md) 表 B、相关 cmd_skill 的 `commands:` 与本文 §3、§4.1。

- [AgentRuntime 设计 §6.4](<../llm_context/AgentRuntime 设计.md>)：runtime 分层、选择与冻结、执行目录及跨端上下文。
- [Agent State Protocol §10](<protocol/Agent State Protocol.md>)：RuntimeRecord、设置、登记与检查协议。
- [Session Directory Protocol](<protocol/Session Directory Protocol.md>)：冻结配置和 binding。
- [Agent Workspace Protocol](<protocol/Agent Workspace Protocol.md>)：Workspace 位置、访问与文件交接。
- [OpenDAN Agent 开发指南 §2.3–2.4](../sdk/OpenDAN_Agent_Dev_Guide.md)：工具源码、cmd_skills 的编写与分发。
- [Session Runtime 改造记录](../../notepads/opendan-primary-runtime-tools-todo.md)：设计裁决、实施差异与历史验证记录；当前环境工具范围以源码和本文为准。
- [用 skill 前不检查工具 TODO](../../notepads/opendan-skill-tools-no-precheck-todo.md)：去掉 baseline 与用前检查、在线项用时下载的裁决（2026-12-10）。
