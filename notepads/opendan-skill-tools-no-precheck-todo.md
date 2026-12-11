# 用 skill 前不检查工具、在线项用时下载 TODO

状态：2026-12-10 立项，未实施。Q1–Q6 待 owner。

来源：
- lucy 12-09 的 AICC 日志：用 AICC Reader 解出的 `logs/aicc/aicc.58290.r20261209_165553_456234.log`，trace `20261209-154906-e5a5c8`，第 4487–4514 行。规划会话派发一个带 `--skill browser` 的 Todo，被主机拒绝，见 §1.1。
- owner 2026-12-10 的原则：
  - 系统里不反复检查工具是否可用。Agent 能看到某个 skill，这个 skill 的工具就可用。
  - 需要一次性按需下载的，在使用工具时触发下载。对 Agent 来说，只是这次调用用的时间长；下载失败再如实告诉 Agent。
  - 扩展包把 skill 和命令分开发行。按 PIKG 的依赖关系，安装 skill 时会装上它依赖的扩展包；现在的 skill 都是自带的。所以在 99.9% 的环境里，“用前不检查”更省 token。

取代的裁决（本 TODO 定稿后，在原文里加注“已被取代”）：
- [runtime 生命周期 TODO](opendan-agent-runtime-lifecycle-todo.md)：
  - 2026-11-04 的裁决 6 与 M5：cmd_skill 声明 `baseline` / `platforms`，冻结时按 session-runtime 过滤；
  - 裁决 28 之后的这句：“skill 与 runtime 只剩一处关系：冻结时按 `baseline / platforms` 过滤手册”。
- [扩展包 TODO](opendan-exttools-cross-platform-todo.md)：
  - §3.9.3 “冻结仍只按 `baseline / platforms` 过滤”；
  - §2 约束里的 “owner 的 baseline 声明与实际探测分离”。

源码基线：buckyos `1499620ae`。工作区里[工具触发子调用 TODO](opendan-tool-subcall-as-tool-result-todo.md)的实施还没提交，它也改 `runner/assembler.rs`、`agent_tool/src/xllm.rs`、`analyze_intent.toml`。本 TODO 等它提交后再开工。

涉及：
- buckyos：
  - Agent 侧：`lib_opendan`、`opendan` 及其 web、`agent_tool`、`jarvis_agent`；
  - 内核与系统服务：`buckyos-api`、`node_executor`、`node_daemon`、`control_panel`、`desktop`；
  - `publish/exttool/ext-core`，以及 `design/`、`doc/`、`sdk/`。
- buckyos-websdk 的 CLI：`skill.ts`、`skill_lint.ts`、`runtime.ts`、`ext_tools.ts`。
- `ext-core` 要发新版本，见 §2.5。

## 0. 要解决的事

1. **去掉“用 skill 前检查工具”的整套机制。** 包括 skill 和运行时声明的 `baseline`、冻结时按它过滤手册、派发时拒绝、提示词里的匹配说明与环境标记、手册后附的缺命令提示，以及自动的工具探测。
2. **在线项改成用的时候按需下载。** 目前只有 ext-core 的 `chromium` 是在线项。命令发现它没下好时，请求下载并等待，期间输出进度；失败时如实报告。
3. **安装 skill 时一并启用它依赖的扩展包**（待 Q5）。这是“看得到就可用”的前提。现在的 skill 都是自带的，ext-core 又随安装包在每个节点播种，所以前两项不依赖这一项。

## 1. 现状（按基线核对）

### 1.1 lucy 这一次

**环境与声明：**
- lucy 的 Zone 是一台 Mac mini，Agent Service 原生运行。
- 原生服务的私有运行时，baseline 取本机桌面驱动报上来的声明，没人声明就是 `standard`（`protocol/runtime.rs:640`、`state/runtimes.rs:185`）。容器里的 Agent 写死为 `extended`。
- 规划会话看到的 `<runtimes>` 行同时写着 `standard` 和 `ext: ok`：ext-core 已装好，前面的对话刚用 agent-browser 登录过网站。
- 规划提示 `skill_select_rule.inc:7` 写死了 “The private runtime is `extended` and meets every official manual”，这在原生服务上不成立。
- browser 手册声明了 `baseline: extended`。

**经过：**
- 规划派发 T01（`--runtime private --skill browser`），被 `require_cmd_skills` 拒绝：`cmd_skills not available on runtime 'private': browser (needs an extended environment; the session-runtime is standard (runtime 'private')); choose another runtime for this work or other manuals`。
- 模型编出一个解释：“显式 `--runtime private` 被当作单机会话”。它改成 `--runtime inherit` 重试，仍被拒，因为冻结到的是同一条记录、同一个声明。
- 最后它取消 T01、T03，重建两个不带手册的 Todo，在任务里写上“先去读 `cmd_skills/browser/SKILL.md`”。

**代价：**
- 多了 2 轮规划推理：输入约 12 万 token（大部分命中缓存），输出 4.4k，约 0.06 美元。
- Todo 列表里多出两条取消记录。
- work 会话失去了冻结时注入的手册。

检查没有拦住任何真正用不了的东西。

### 1.2 现在判断“工具能不能用”的地方

| # | 位置 | 依据 | 作用 |
|---|---|---|---|
| 1 | 手册 front matter 的 `baseline` / `platforms`。19 份官方手册都有 `baseline:`，其中 5 份是 extended（browser、buckyos_app_dev、buckyos_dev_release、garden_build、reading_sources）；没有一份声明 `platforms` | 声明 | 安装和 lint 时校验取值，供下面几处比对 |
| 2 | 运行时的 `RuntimeCaps.baseline`：容器私有运行时是 extended；原生私有运行时取桌面驱动的声明；其它运行时取节点策略 `OwnerAgentsPolicy.baseline` 或设备 `ExecutorProfile.baseline`；缺省都是 standard。owner 在 Desktop 设置 > Agent 运行时里声明 | 声明（注释原文是 “never probed”） | 同上 |
| 3 | 冻结时的 `freeze_config`（`state/behaviors.rs:425-444`） | 1 对 2，加上探测快照 | 不满足的手册不注入，列进 “Not available”；缺的命令写进 `missing_commands` |
| 4 | 派发：`create_sub_session` 给带 `cmd_skills` 的子会话设 `require_cmd_skills`（`api.rs:1351`），来源有 Todo 的 `--skill`（`todos.rs:161`）和 `create-worksession --cmd-skill`（`xagent_cli.rs:1535-1565`）；`skills.import` 也设（`opendan/src/service.rs:443`）。拒绝在 `api.rs:491-509` | 同上 | Todo 变 Blocked。lucy 这次就停在这里 |
| 5 | 探测 `check_baseline` / `check_commands`（`runtime/mod.rs:1096-1227`）。在登记、Agent Service 启动、设置变化、`runtimes.check`，以及**每次** `skills.status`（`opendan/src/home.rs:466-495`）时运行。节点运行时上是一次远程 shell，对约 60 个名字跑 `command -v`；`--full` 再逐个跑 `--version` | 实测快照 | 写 `baseline_check` / `tools_check`，供 3、6、7 使用 |
| 6 | 提示词，详见下方列表 | 让模型自己匹配 | 每个规划类会话固定多出约 1.5 KB 说明。lucy 这次就是被其中互相矛盾的文字带偏的 |
| 7 | Skills 页（OpenDAN web `Skills.tsx`）按运行时显示 Not available / partial / ready；`agent-session skill status` 同样 | 5 的结果 | 给 owner 看 |
| 8 | `bind_or_verify` 按 `requirement.tools` 拒绝（`runtime/mod.rs:935-946`） | 实测 | 没有任何代码设置这个字段 |
| 9 | 用的时候，chromium 没下好：`bin/chromium` 打印提示后退出 127；`page-render` 退出 6；Agent Service 的 `browser.ensure` 报 `browser_unavailable`，agent-browser 退出 3，让 owner 去设置里下载（`opendan/src/browser/process.rs:99-139`） | 用时 | 只报错，不下载 |

第 6 行“提示词”具体包括：
- `<runtimes>` 每行的 `standard` / `extended`、`ext: …`、dev helpers、commands 段（`runtime/mod.rs:724-786`）；
- `<runtime>` 行的 “standard environment”（`runner/background.rs:111-137`）；
- xllm 的 “Environment baseline”（`agent_tool/src/xllm.rs:2952`）；
- Todo XML 里的 `baseline=`（`todo_tools.rs:436`）；
- 手册后附的 “This runtime has no …” 和 “Not available on this session's runtime”（`assembler.rs:801-814`）；
- `skill list` 的 “needs: extended environment”（`xagent_cli.rs:1843-1856`）；
- Jarvis 的文字，见 §2.4。

第 3、4 处用的是声明，第 5 处是快照，只有第 9 处是在用的时候判断。声明和事实不一致时，拦截按声明走。

还有一处错误：`known_missing_commands`（`skills.rs:449-462`）把“在线项还在等下载”也算作缺失。于是手册后面会写 “This runtime has no `chromium` … enable an extension package”，而实际上包已经装了，只是浏览器还没下好。

### 1.3 在线项怎么下载

- **谁下载：** 只有各节点 node_daemon 的 reconciler（`node_daemon/src/ext_tools.rs`）。平时 15 秒一轮，有下载在跑时 2 秒一轮。
- **单飞：** 同一节点的同一项只有一个下载（`downloads` 表，`:784`、`:1052-1055`）。下载中收到的新请求，只会更新这次下载要答复的 `request_ms`。
- **什么时候下：**
  - `auto` 项在包装好后自动下载一次。chromium 是 `auto` 项。
  - 有人写请求键 `nodes/<node>/ext_tools_online/<item>`。写的一方是 control-panel 的 `ext_tools.download`（入口有 Desktop 设置、Agent Browser 的下载面板、`buckyos ext-tools download`），或者 node_daemon 的本地模型运行时（直接写）。
  - 失败后不自动重试，重启后也不重试，只有新请求才会重下（`plan_online`，`:45-67`）。
- **状态记录：** `tools/online/<id>.json`，取值为 `missing | downloading | ready | failed`；下载中每秒更新 `downloaded_bytes`。节点还向 Zone 上报 `nodes/<node>/ext_tools/<id>`，进度 1% 一档。
- **“请求并等待”的先例：** 本地模型运行时的 `ensure_items`（`node_daemon/src/model_runtime/detect.rs:515-588`）。它写请求键，每 2 秒看一次记录并报进度；300 秒没人应答算失败；失败过的项 10 分钟后才再请求。
- **权限：** `ext_tools.download` 对没有期望记录的包按 High 风险处理（`control_panel/src/app_install_frontdoor.rs:150-153`）。只靠安装包播种、从没在管理页勾选过的 ext-core 正是这种情况，所以 Agent 调它要 owner 密码。这是读代码得出的结论，没有实测。
- **哪些命令依赖在线项：** 只有 ext-core 的 `chromium` 和 `page-render`（manifest 里写 `needs: ["chromium"]`）。agent-browser 经 Agent Service 用同一个浏览器。ext-fonts、ext-model-loader 的在线项都不是 `auto`，也没有命令依赖它们。

### 1.4 下载等待会碰到的超时

- **`shell` 工具：** 一次调用里最多等 25 秒，之后命令转成后台任务继续跑。Agent 看到“仍在运行”和输出尾部，任务结束时结果作为新输入回来（`agent_tool/src/task_model.rs:22-29`、`llm_bash.rs:1590-1640`）。命令总超时默认 30 分钟。在 shell 里等下载可以走这条路。
- **agent-browser：** 它到 Agent Service 的每次 kRPC 都有 60 秒硬超时（`publish/exttool/ext-core/browser/krpc.mjs:8-24`），所以 `browser.ensure` 不能在一次调用里等完下载。
- **下载引擎：** 连接 30 秒、停滞 60 秒、总长 2 小时。

### 1.5 skill 与扩展包的依赖

- skill PIKG 只有文本，没有依赖字段：`pikg.rs:1192-1201` 会拒绝带 `deps` 的子包 meta。依赖由手册的 `commands:` 对照扩展包目录的 `provides` 反推，这是 2026-11-09 的裁决。
- 安装 skill 时只给推荐：`skills.install_plan` 附上 `command_status` 和 `recommended_packages`，CLI 提示 “buckyos ext-tools enable …”。不会自动启用扩展包。
- 扩展包的启用是 Zone 级的：管理员勾选后写入 `system/ext_tools/desired/<id>`，scheduler 再投影到每个节点。安装包带的 ext-core 种子会在每个节点上播种。
- 独立执行器（用 daemon URL 加入的设备）不带扩展包。

## 2. 方案

### 2.1 规则

- **只在用的时候判断。** 冻结、派发、提示词里都不再按环境去匹配手册。
- **能看到就能用。** Agent 能看到的 skill（已安装、owner 没关、scope 合适）都可以被点名、被注入。
- **用的时候，按命令的情况处理：**
  - 命令在：照常运行。
  - 包在，但在线项没下好：请求下载并等待，输出进度，下好后接着运行。
  - 下载失败：如实报告失败的是哪一项、原因是什么；下次再用会重新请求。
  - 包不在：shell 返回的 `command not found` 就是如实的结果（见 §5）。
- **只保留“点名错了”这一类检查：** 不存在的 skill、owner 关掉的、只用于对话的（`check_named_skills`，`state/behaviors.rs:539-572`）。这些不是环境问题。
- **运行时可用性探测不变：** 执行器连不连得上、平台、桌面，都照旧。

### 2.2 A：去掉 baseline 和冻结时的过滤

1. **删 `RuntimeBaseline` 枚举**（`buckyos-api/src/app_schema.rs:547-570`）以及它的 `meets`。
2. **skill 侧：**
   - 删 `SkillMeta.baseline`、`unmet_on` 里的 baseline 部分、`skill_requirements` 里的 baseline 解析，以及 `skill_meta` 里“取值不对就按 extended 处理”那段。
   - front matter 里的 `baseline:` 读到就忽略。安装、lint、`revise` 都不再校验它。
   - `platforms` 怎么处理见 Q1。
3. **运行时侧：** 删 `RuntimeCaps.baseline`、`RuntimeRegister.baseline`、`builtin_runtimes` 里的两处赋值（`:640`、`:675`）、`FrozenRuntime::baseline()`，以及 `state/runtimes.rs` 里从桌面驱动和节点 describe 学 baseline 的几处（`:185`、`:213-216`、`:469-487`）。`same_registration` 不再比较 baseline。
4. **执行器与策略：** `OwnerAgentsPolicy.baseline`、`ExecutorProfile.baseline`、`ExecutorRuntimeInfo.baseline` 不再写出，只在读旧数据时接受（§2.7）。`node_executor` 的 describe 不再报这个字段（`stream.rs:811`）。
5. **设置入口：**
   - control-panel 的 `node.owner_agents_set` 去掉 `baseline` 参数，`NodeRuntimeOffer` 去掉 `baseline` 字段（`agent_runtimes.rs`）。
   - Desktop `AgentRuntimeDialogs.tsx` 去掉“声明的环境”下拉（加设备、改节点两处），`AgentRuntimesPage.tsx:34-39` 同步改；删掉 i18n 的 `settings.runtimes.baseline*`。
   - `user_mgr.ts` 和 mock 同步。
6. **agent_tool：** 删 `RuntimeConfig.baseline`、`RuntimeInfo.baseline` / `with_declared`、`TodoAttempt.baseline`、`AttemptTarget.baseline`。
7. **冻结：** 删 `FrozenPrompt.unavailable_cmd_skills`、`UnavailableCmdSkill`、`CmdSkill.missing_commands`、`known_missing_commands`。`freeze_config` 只剩名字和 scope 的处理。
8. **派发：** 删 `require_cmd_skills`。它现在唯一的作用就是这个拒绝，名字检查在 `check_named_skills` 里，不受影响。`SessionSpec` 去掉这个字段，三处设置它的地方同步。
9. **死代码：** 没有代码设置 `requirement.tools`，删掉它和 `bind_or_verify` 里检查它的那段。

### 2.3 B：去掉自动的工具探测（方式待 Q3）

1. `check_record` 不再调 `check_baseline` / `check_commands`，只做 observe 和 probe（可达、平台、桌面、roots）。登记、启动、设置变化时照旧调它。
2. `skills.status` 不再跑检查。页面显示什么由 Q2 决定。
3. `baseline.rs`：
   - **删：** `EXTENDED_TOOLS` 和分级、`evaluate`、各级的 required 集合，以及 `EXTENDED_TOOLS` ↔ `ext-manifest.json` 的一致性测试。
   - **留：**
     - `STANDARD_TOOLS`：`install_entries` 布入口要用这份清单，`EXT_TOOLS_RESERVED_COMMANDS` 也照它；
     - 同文件里与检查无关的函数：`tool_cache_env`、`managed_tool_dirs`、`playwright_env`、`session_identity_env`、`run_host_entry`、`install_entries`；
     - 如果按 Q3 保留诊断命令，就留下它用到的 `resolve_probe` / `resolve_locally`。
4. 从运行时记录里去掉 `BaselineCheck`、`ToolsCheck`、`ExtCheck`。诊断结果只放在返回值里，不存进记录。
5. runtime 页继续显示“本机装了哪些扩展包”（`RuntimeExtPackages`，来自安装记录，不是探测）。

### 2.4 C：提示词与手册

1. **运行时行：**
   - `runtime_line` / `runtime_entry` 去掉 baseline、ext、dev helpers、commands 这几段；保留 id、名字、connector、平台、可用性、桌面、flags、desc。
   - `<runtime>` 行和 `background.rs` 的 `commands_line` 去掉 “X environment”。
   - xllm 去掉 “Environment baseline”，Todo XML 去掉 `baseline=`。
2. **其它代码生成的文字：**
   - `commands_section` 删掉两段：缺命令提示、不可用列表。
   - `skill list` 删掉 `needs:` 标记（`skill_line`）。
3. **Jarvis：**
   - `behaviors/skill_select_rule.inc`：删第 7、9 行；第 5 行去掉 “what it needs”；第 8 行只留“未知的、owner 关掉的、只用于对话（`[ui]`）的手册会被拒绝”。
   - 删 `analyze_intent.toml:87`；`plan_simple.toml:19` 的 `<runtimes>` 列说明里去掉 baseline。
   - 写手册的指引不再要求声明 baseline（platforms 看 Q1）：`skill_import.toml:26`、`skill_authoring/SKILL.md:5,31-34,39`、`skill_authoring/references/draft.md:24,26`、`goal_skills/self_improve_manuals/SKILL.md:30`。
   - 删去相关说法：`ui_core/references/sessions.md:26`、`opendan_agent_dev/references/authoring.md:48` 与 `references/sessions.md:2`、`buckyos_admin/references/runtimes.md:11,13` 与 `references/storage-tools.md:19-20`、`buckyos_app_dev/SKILL.md:26` 与 `references/page-tests.md:3`。
   - 19 份 `cmd_skills/*/SKILL.md` 删掉 `baseline:` 行；`test/skills_pikg_sample/skills/cmd_skills/hello/SKILL.md:6` 同样处理。
   - `browser/references/operations.md:28-35` 改写成：
     - 浏览器第一次在某个节点上用时会下载（约 200 MB），命令会等，期间打印进度；
     - 下载失败就如实告诉用户，下次再用会重新下载；
     - `command not found` 说明这个运行时没有 ext-core。
4. **效果：** 规划类会话（plan_simple、goal、analyze_intent 都引入了 `skill_select_rule.inc`）的固定文字少约 1.5 KB，每个 `<runtimes>` 行也变短。更要紧的是，提示词里不再出现两种互相矛盾的环境说法。

### 2.5 D：在线项用时下载

1. **共用原语 `ensure_online_item`。** 从 `ensure_items` 提出来，放进 `buckyos-api` 的 `ext_tools_install/online.rs` 旁。行为：
   - 看记录：`ready` 直接返回路径；`downloading` 就等；`missing` / `failed`，而且没有比记录更新的未答请求时，发一次请求再等。请求怎么发由调用方给出。
   - 等待时每 2 秒看一次本机记录，就绪以本机记录为准；进度取 `downloaded_bytes / size_bytes`。如果是 Docker 在 VM 里的卷目标，本机记录看不到下载中途的进度，就改看节点上报。
   - 结束：`ready` 返回路径；`failed` 返回记录里的错误；请求 300 秒没人应答，就报“节点没有应答下载请求”。
   - 一次使用最多发一次请求。原语自己不下载，下载仍然只由 reconciler 做，它的单飞不变。
   - 本地模型运行时改用这个原语，保留它现在的 10 分钟重试间隔。
2. **请求怎么发（Q4）：** 建议对“该节点已装的包里、某个命令 `needs` 的在线项”的请求，不按包变更处理。control-panel 的 `ext_tools.download` 对这类请求不要 owner 密码，Agent 和 Agent Service 都可以发；其它在线项（字体、模型引擎）仍按现在的规则。
3. **agent-browser：**
   - Agent Service 的 `browser.ensure` 遇到 `not_downloaded` 时，按原语的规则发请求，然后立刻返回 `downloading {downloaded_bytes, size_bytes}`，不在这次 RPC 里等。
   - agent-browser 客户端循环调用 `browser.ensure`，每 10 秒往 stderr 打一行进度，例如 `agent-browser: first use on this node: downloading the browser (ext-core online item chromium), 37% of 182 MB`。就绪后接着执行原来的命令。
   - 下载失败时退出 3，消息写明失败原因，并说明再用会重新下载。
   - 每次 kRPC 仍在 60 秒内返回。在 Agent 这边，shell 调用 25 秒后转成后台任务，输出尾部就是进度行；下完后命令继续执行。
   - `agent-browser status`：浏览器没下好时显示“第一次使用时下载”，不再显示“不可用”。
4. **`chromium` launcher 和 `page-render`：**
   - 涉及位置：`ext-core/build.sh:179-201` 的 POSIX 版 launcher、`:812-816` 的 Windows `.cmd` 版，以及 `page-render` 的 `runtime.mjs` 里的 `BROWSER_NOT_HERE`。
   - 找不到浏览器时先调用 `buckyos ext-tools ensure ext-core chromium`：这是 websdk 的新子命令，规则同原语，经 control-panel 请求，再轮询 `ext_tools.status`，进度打到 stderr。成功后接着运行，失败才退出 127 / 6。
5. **发版顺序：** agent-browser 客户端、launcher、page-render 都在 ext-core 包里，要一起发 ext-core 新版本。先发 ext-core，再在 buckyos 里提钉住的版本号。
6. **workflow：** `page.render`（`workflow/src/functions/media/page.rs:268-279`）遇到 `tools_missing` 时，核对它给 page-render 的超时能不能容下一次下载。容不下就调大，或者在这种情况下重新排队，不直接报失败。
7. **手动入口不变：** Desktop 设置和 Agent Browser 里的手动下载按钮保留，owner 仍可提前下载。

### 2.6 E：安装 skill 时启用依赖的扩展包（待 Q5）

1. 安装 skill（`skills.install`，包括 PIKG 和草稿）时，`commands:` 里节点上没有的命令，按现有的反推得到 `recommended_packages`。在同一个确认页列出“将一并启用的扩展包”；确认后写期望状态，走管理页勾选的同一路径、同一套权限。
2. 没有任何包提供的命令，确认页如实列出“需自备”，但不拦安装。
3. 装好之后，用的时候不再检查。

### 2.7 兼容

ver0 已经公开发布，新版本必须能读旧数据。

- **system config：** `OwnerAgentsPolicy` 和设备的 `ExecutorProfile` 都是 `deny_unknown_fields`，旧 Zone 里存着 `baseline`。这个字段保留为“读入即忽略、不再写出”（`#[serde(default, skip_serializing)]`），注释写明原因和 ver0。
- **执行器 describe：** `ExecutorRuntimeInfo` 也是 `deny_unknown_fields`。旧版执行器还会发 `baseline`，新的 Agent Service 要能收下；新执行器不再发，而旧 Agent Service 那边这本来就是可选字段。
- **Agent State：** `runtime_record` 去掉 `caps.baseline`、`baseline_check`、`tools_check`，按 Agent State Protocol 的惯例把 `RUNTIME_RECORD_VERSION` 升到 6。读 v5 记录时忽略这三项（`RuntimeCaps` 本来就不拒未知字段）。
- **已冻结的会话：** `config.json` 里的 `unavailable_cmd_skills`、`missing_commands` 读入时忽略（所在结构不拒未知字段，已核对）。旧会话当初被排除的手册不补注入。
- **旧的或第三方的 skill：** `baseline:`、`platforms:` 行读到就忽略，不报错。websdk 的 `skill_lint` 不再校验它们。
- **不做数据迁移。**

### 2.8 文档

- **`design/opendan/OpenDAN Agent-Session-Runtime.md`：** 整篇讲的就是这套机制。§3–§5 重写为：命令来自核心与扩展包，用的时候才判断，在线项用时下载。
- **要同步改的其它设计文档：**
  - `design/opendan/protocol/Agent State Protocol.md:384-386`
  - `design/opendan/protocol/Session Directory Protocol.md:101,454`
  - `design/opendan/Agent TodoList.md:57,103`
  - `design/sdk/OpenDAN_Agent_Dev_Guide.md:82-88`
  - `design/llm_context/AgentRuntime 设计.md`
  - `design/llm_context/agent_tool/OpenDAN AgentTool 开发指南.md:43`
  - `design/app_service/paios容器需求.md:265-270,290`（还有 §6.4 在线项的触发规则 `:337`）
  - `design/workflow/media tool baseline.md:99`
  - `design/llm_context/LLM Understand Media.md`
  - `design/pikg/format.md:231`
- **对外文档：** `doc/xllm-cmd-skills.md`、`doc/xllm-agent-runtime.md`、`doc/glossary.md`、`sdk/app-skills.md`，以及它们的 zh_CN、fr 版本。
- **`AGENTS.md:213`。**
- **notepads：** 在“取代的裁决”列出的几处加注。

## 3. 任务

按提交顺序排列。

1. **websdk：** `skill_lint.ts` 不再校验 `baseline` / `platforms`；`skill.ts` 的 `skill status` 按 Q2 改；`runtime.ts` 去掉 `baseline=`；新增 `ext_tools.ts` 的 `ensure` 子命令（§2.5 第 4 条）。先推 websdk，再同步 `src/rootfs/libexec/buckyos-tool/cli/modules/`。
2. **buckyos-api / node_executor / control_panel：**
   - `RuntimeBaseline` 及字段按 §2.2 第 1、4、5 条和 §2.7 处理；
   - `ext_tools.download` 的权限按 Q4 改；
   - `ensure_online_item` 原语加单测：`ready` / `downloading` / `missing` / `failed` / 无应答，以及一次使用只请求一次。
3. **node_daemon：** 本地模型运行时改用 `ensure_online_item`，行为不变（现有测试通过即可）。
4. **lib_opendan / agent_tool / opendan：** §2.2 第 2、3、6–9 条、§2.3、§2.4 第 1、2 条，Agent Service 的 `browser.ensure`（§2.5 第 3 条），`skills.status` 与 Skills 页（Q2），runtime 页（Q3）。
5. **Desktop：** 设置页按 §2.2 第 5 条改；`i18n/settings.ts`（中、英）和 `i18n/locales/*.json`（另外 8 种语言）同步删键。
6. **Jarvis 文字和手册：** §2.4 第 3 条。
7. **ext-core：** agent-browser 客户端循环、chromium launcher（POSIX 和 Windows）、page-render（§2.5 第 3、4 条）。发新版本（tag 推上去后，Release 那步可能 403，需要手工建），再在 buckyos 里提钉住的版本号。
8. **workflow：** `page.render` 的超时核对（§2.5 第 6 条）。
9. **测试与生成物：**
   - 删掉或改写 §1.2 涉及的测试：
     - `lib_opendan`：`baseline.rs` 的分级测试、`skills_command_tests.rs`、`tests/session_runtime.rs` 的 `cmd_skills_follow_the_session_runtimes_declared_baseline`、`tests/runtimes.rs`、`tests/xagent_cli.rs` 的 `runtime_baseline_*`；
     - `agent_tool`：`runtime/tests.rs:785-822`；
     - `node_executor`：`tests/host_ext_tools.rs`；
     - `control_panel`：`agent_runtimes.rs`、`agent_mgr.rs` 的相关用例；
     - e2e：OpenDAN web 的 `skills.spec.ts`、`home.spec.ts`，Desktop 的 `settings.spec.ts`、`agent-setup.spec.ts`。
   - 用 `lib_opendan/examples/fixtures.rs` 重新生成 `test/opendan/schema` 和 fixtures；更新 `llm_context/tests/vectors/prompt_assembly.json`。
10. **文档：** §2.8。
11. **E（如果 Q5 同意做）：** 单独提交，§2.6。

## 4. 验收

1. **测试全过：**
   - Rust：`cargo test -p libopendan --no-fail-fast -- --test-threads=1`，以及 `-p opendan`、`-p agent_tool`、`-p buckyos-api`、`-p node_executor`、`-p node_daemon`、`-p control_panel`；
   - e2e：OpenDAN web、Desktop 的相关用例；websdk 测试。
   - 对照 HEAD 的基线失败清单：只允许原有的失败。
2. **提示词里不再有环境说法：** `prompt_assembly.json` 和规划会话的实际系统提示里，不再出现 `baseline`、`extended environment`、`ext:`、“Not available on this session's runtime”。对同一个规划请求比较改动前后的系统提示字节数，记进实施记录。
3. **回放 lucy 的场景：** 在原生 Agent Service 的 Zone 上（Apple Silicon 测试 Mac 的开发 Zone），让规划会话派发一个 `--runtime private --skill browser` 的 Todo。预期它直接启动，work 会话的系统提示里有 browser 手册。
4. **按需下载：**
   - **准备：** 删掉节点上的 `tools/online/chromium*`，或者换成一个还没下载的版本。
   - **首次使用：** 在 work 会话里第一次执行 `agent-browser open <url>`。预期只发一次请求；shell 调用转成后台任务后，输出尾部是进度行；下完后页面照常打开。
   - **并发：** 两个会话同时用，节点只下载一次。
   - **失败：** 断网，或把下载源指到一个不可达的地址。预期报出下载失败的原因，退出码 3。恢复网络后再用一次，重新下载并成功。
   - `chromium --version` 和 `page-render` 按同样的步骤验证。
5. **兼容：** 在 VM 300–303 的 ver0 环境上，先在设置里给节点声明 baseline，并跑一个冻结了手册的会话，然后升级到新版本。预期节点策略、设备、运行时记录、旧会话都能正常读出，界面不报错。

## 5. 不做（以及不加的机制）

- **不为“包没装”加垫片或额外提示。** `command not found` 就是如实的结果。真正用到的手册（browser）里已经写了该怎么办。
- **用时不启用整个扩展包。** 包只通过三条路进来：管理员勾选、安装包种子、安装 skill（E）。
- **不改 reconciler。** 仍然只有它下载，单飞、状态机、“失败不自动重试”都不变；按需下载只是“发请求并等待”。
- **不改运行时可用性探测。**
- **不做数据迁移。** 旧字段读入后忽略。
- **不改手动下载入口。**
- **不给 skill 加新字段。**

## 6. 顺带发现，不在本 TODO

1. `online_begin` 不加锁，而且会清掉该项的 staging（`buckyos-api/src/ext_tools_install/online.rs:387-411`）。现在只有 reconciler 下载，所以没问题，本方案也保持这一点。以后如果出现第二个下载方，两边会互相踩。
2. 下面几处与事实不符，会随本 TODO 一起删改：
   - `skill_select_rule.inc:9` 提到的 `installed on:`，没有任何代码输出它；
   - `analyze_intent.toml:87` 说 `<runtime>` 里写着 baseline，其实没有；
   - `OpenDAN Agent-Session-Runtime.md` §5 还写着已经删掉的 `AgentSettings.runtimes[id].baseline`。

## 7. 待 owner 裁决

| # | 问题 | 建议 | owner 答复 |
| --- | --- | --- | --- |
| Q1 | skill 的 `platforms` 怎么处理 | 和 `baseline` 一样删去：字段读入即忽略，不过滤也不拒绝。官方手册没有一份声明它。只适用某个平台的手册，在描述里用文字说明即可；用错了平台，命令不存在，会如实报错。备选：保留为“能不能看到”的过滤，会话运行时的 OS 不符就不列出。但在多运行时下，列表按哪个运行时算，又得再定规则 | |
| Q2 | Skills 页和 `skill status` 显示什么 | 去掉按运行时显示的“不可用 / 部分 / 就绪”，也去掉运行时选择。改成显示：这份手册的命令来自哪些扩展包，这些包是否已启用。数据来自安装记录和期望状态，不跑探测 | |
| Q3 | 运行时的工具检查还留不留 | 不再自动做。只留 `xagent runtime check <id> --commands a,b [--full]` 作为诊断，结果只在返回值里，不存进记录，也不进提示词。runtime 页的 Check 按钮只重新探测可达性和平台。删掉 `xagent runtime baseline` | |
| Q4 | 按需下载的请求，谁可以发、要不要密码 | “该节点已装的包里、有命令 `needs` 的在线项”的下载请求，不算包变更。Agent、Agent Service 发起都不要 owner 密码；其它在线项仍按现在的规则。chromium 是 `auto` 项，包装好后本来就会自己下，这里只是在失败后或下载中再请求一次 | |
| Q5 | E（安装 skill 时启用依赖的扩展包）是否在本 TODO 里做；依赖怎么得出 | 做，但排在 A–D 之后单独提交。依赖沿用 `commands → provides` 的反推：推荐结果已经有了，只差确认后写期望状态。不给 skill PIKG 加显式依赖字段。如果您说的“按 PIKG 的依赖关系”指的是显式声明，请改答 | |
| Q6 | 下载失败后什么时候再试 | 每次使用都可以重新请求一次（一次使用最多一次），不设最小间隔。网络不通时，每次用都会很快失败并如实报告。本地模型运行时保留它现在的 10 分钟间隔 | |
