# 用 skill 前不检查工具、在线项用时下载 TODO

状态：2026-12-10 立项；同日 owner 答复 Q1–Q6（§7），已按答复修订，未实施。E（安装 skill 时带上扩展包）按 Q5 改走 PIKG 的包级依赖，另立 TODO（§2.6）。

来源：
- lucy 12-09 的 AICC 日志：用 AICC Reader 解出的 `logs/aicc/aicc.58290.r20261209_165553_456234.log`，trace `20261209-154906-e5a5c8`，第 4487–4514 行。规划会话派发一个带 `--skill browser` 的 Todo，被主机拒绝，见 §1.1。
- owner 2026-12-10 的原则：
  - 系统里不反复检查工具是否可用。Agent 能看到某个 skill，这个 skill 的工具就可用。
  - 需要一次性按需下载的，在使用工具时触发下载。对 Agent 来说，只是这次调用用的时间长；下载失败再如实告诉 Agent。
  - 扩展包把 skill 和命令分开发行。按 PIKG 的依赖关系，安装 skill 时会装上它依赖的扩展包；现在的 skill 都是自带的。所以在 99.9% 的环境里，“用前不检查”更省 token。

取代的裁决（本 TODO 实施时，在原文里加注“已被取代”）：
- [runtime 生命周期 TODO](opendan-agent-runtime-lifecycle-todo.md)：
  - 2026-11-04 的裁决 6 与 M5 中 `baseline` 的部分：cmd_skill 声明基线，冻结时按 session-runtime 的基线过滤。`platforms` 的部分保留（Q1）。
  - 裁决 28 之后的这句：“skill 与 runtime 只剩一处关系：冻结时按 `baseline / platforms` 过滤手册”。改后只剩 `platforms`。
- [扩展包 TODO](opendan-exttools-cross-platform-todo.md)：
  - §3.9.3 “冻结仍只按 `baseline / platforms` 过滤”；
  - §2 约束里的 “owner 的 baseline 声明与实际探测分离”；
  - §3.9.3 中“skill 依赖扩展包，沿用 `commands` → `provides` 反推”：改为走 PIKG 的包级依赖（Q5）。

源码基线：buckyos `87de007d6`。与本 TODO 重叠的[工具触发子调用](opendan-tool-subcall-as-tool-result-todo.md)已在 `2a8bc0bc6` 提交；本文引用的行号已重新核对，没有变化。

涉及：
- buckyos：
  - Agent 侧：`lib_opendan`、`opendan` 及其 web、`agent_tool`、`jarvis_agent`；
  - 内核与系统服务：`buckyos-api`、`node_executor`、`node_daemon`、`control_panel`、`desktop`、`workflow`；
  - `publish/exttool/ext-core`，以及 `design/`、`doc/`、`sdk/`、`AGENTS.md`。
- buckyos-websdk 的 CLI：`skill.ts`、`skill_lint.ts`、`runtime.ts`、`ext_tools.ts`。
- `ext-core` 要发新版本，见 §2.5。

## 0. 要解决的事

1. **去掉“用 skill 前检查工具”的整套机制。** 包括 skill 和运行时声明的 `baseline`、冻结时按它过滤手册、派发时按它拒绝、提示词里的匹配说明与环境标记、手册后附的缺命令提示，以及自动的工具探测。skill 的 `platforms` 保留（Q1）。
2. **在线项改成用的时候按需下载。** 目前只有 ext-core 的 `chromium` 是被命令依赖的在线项。命令发现它没下好时，请求下载并等待，期间输出进度；失败时如实报告。谁先用到谁发起，谁都可以发起（Q4）；连续失败后有最小间隔（Q6）。
3. **安装 skill 时带上它依赖的扩展包。** owner 定为走 PIKG 的包级依赖，不做到单个 skill 里（Q5）。这要先定 PIKG 格式，另立 TODO，本 TODO 不做。现在的 skill 都是自带的，ext-core 又随安装包在每个节点播种，所以本 TODO 不依赖这一项。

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

- skill PIKG（`agent_skills`）只有文本，没有依赖：
  - 带非空 `deps` 的子包 PackageMeta 会被拒（`pikg.rs:1192-1201`）；
  - CLI 产出的完整包还要求自包含、没有第三方 deps（`design/pikg/format.md:152`）。
- 现在的依赖由手册的 `commands:` 对照扩展包目录的 `provides` 反推（2026-11-09 裁决），只用于给推荐：`skills.install_plan` 附上 `command_status` 和 `recommended_packages`，CLI 提示 “buckyos ext-tools enable …”。不会自动启用扩展包。
- 扩展包之间已有包级依赖：`ext-manifest.json` 的 `requires`，节点按依赖先装被依赖的包。
- 扩展包的启用是 Zone 级的：管理员勾选后写入 `system/ext_tools/desired/<id>`，scheduler 再投影到每个节点。安装包带的 ext-core 种子会在每个节点上播种。
- 独立执行器（用 daemon URL 加入的设备）不带扩展包。

## 2. 方案

### 2.1 规则

- **只在用的时候判断。** 冻结、派发、提示词里都不再按环境去匹配手册。
- **能看到就能用。** Agent 能看到的 skill（已安装、owner 没关、scope 合适、平台对得上）都可以被点名、被注入。
- **用的时候，按命令的情况处理：**
  - 命令在：照常运行。
  - 包在，但在线项没下好：请求下载并等待，输出进度，下好后接着运行。
  - 下载失败：如实报告失败的是哪一项、原因是什么。下次再用会重新请求；连续失败后，间隔内的请求直接得到上次的失败和下次重试的时间（§2.5 第 3 条）。
  - 包不在：shell 返回的 `command not found` 就是如实的结果（见 §5）。
- **`platforms` 是唯一保留的静态声明（Q1）。**
  - 不鼓励平台相关的 skill。
  - 声明了的，会话运行时的 OS 不在其中就不注入；点名给这样的运行时的 work，派发时拒绝。
  - 它不探测任何东西，官方手册也都不声明，所以平时没有开销。
- **派发时还保留的检查：** 不存在的 skill、owner 关掉的、只用于对话的（`check_named_skills`，`state/behaviors.rs:539-572`），以及上面的平台。这些都不是环境问题。
- **运行时可用性探测不变：** 执行器连不连得上、平台、桌面，都照旧。

### 2.2 A：去掉 baseline，冻结和派发只看平台

1. **`RuntimeBaseline` 枚举**（`buckyos-api/src/app_schema.rs:547-570`）：删掉 `meets` 和所有用到它做判断的地方。类型本身保留，只给三处旧字段反序列化用（§2.7）。
2. **skill 侧：**
   - 删 `SkillMeta.baseline`、`unmet_on` 里的 baseline 部分、`skill_requirements` 里的 baseline 解析。
   - `skill_meta` 原来把取值不对的声明一律当作 extended。改为：`baseline:` 读到就忽略；`platforms` 里不认识的值不匹配任何平台，范围只会变窄，不会变宽。
   - 安装、lint、`revise` 不再校验 `baseline`，`platforms` 照旧校验。
3. **运行时侧：** 删 `RuntimeCaps.baseline`、`RuntimeRegister.baseline`、`builtin_runtimes` 里的两处赋值（`:640`、`:675`）、`FrozenRuntime::baseline()`，以及 `state/runtimes.rs` 里从桌面驱动和节点 describe 学 baseline 的几处（`:185`、`:213-216`、`:469-487`）。`same_registration` 不再比较 baseline。
4. **执行器与策略：** `OwnerAgentsPolicy.baseline`、`ExecutorProfile.baseline`、`ExecutorRuntimeInfo.baseline` 保留在结构里，只为读旧数据（§2.7）：不再写出，也不再读来做判断。`node_executor` 的 describe 不再报这个字段（`stream.rs:811`）。
5. **设置入口：**
   - control-panel 的 `node.owner_agents_set` 照旧接受 `baseline` 参数但忽略它（已发布的 kRPC 参数要继续能读）；`NodeRuntimeOffer` 去掉 `baseline` 字段（`agent_runtimes.rs`）。
   - Desktop `AgentRuntimeDialogs.tsx` 去掉“声明的环境”下拉（加设备、改节点两处），`AgentRuntimesPage.tsx:34-39` 同步改；删掉 i18n 的 `settings.runtimes.baseline*`。
   - `user_mgr.ts` 和 mock 同步。
6. **agent_tool：** 删 `RuntimeConfig.baseline`、`RuntimeInfo.baseline` / `with_declared`、`TodoAttempt.baseline`、`AttemptTarget.baseline`。
7. **冻结：**
   - 删 `CmdSkill.missing_commands` 和 `known_missing_commands`。
   - `FrozenPrompt.unavailable_cmd_skills` / `UnavailableCmdSkill` 保留，但只记平台不符的手册。
   - `freeze_config` 只剩名字、scope、平台的处理。
8. **派发：** `require_cmd_skills` 保留，拒绝理由只剩平台。
   - 文字改为：`` `<name>` runs on <platforms>; runtime `<id>` is <os>: put this work on a runtime of one of them, or leave the manual out ``。
   - lucy 那次的 baseline 拒绝不会再出现。
9. **死代码：** 没有代码设置 `requirement.tools`，删掉它和 `bind_or_verify` 里检查它的那段。

### 2.3 B：去掉自动的工具探测（Q2、Q3 按建议）

1. **运行时记录：**
   - `check_record` 不再调 `check_baseline` / `check_commands`，只做 observe 和 probe（可达、平台、桌面、roots）。登记、启动、设置变化时照旧调它。
   - 从运行时记录里去掉 `BaselineCheck`、`ToolsCheck`、`ExtCheck`。
2. **诊断命令：**
   - 只留 `xagent runtime check <id> [--commands a,b] [--full]`，结果只在返回值里，不存进记录，也不进提示词。
   - 删掉 `xagent runtime baseline`；`xagent ext-tools check` 也删去，它读的是 `baseline_check`。`ext-tools status` 读安装记录，保留。
3. **runtime 页：**
   - Check 按钮只重新探测可达性和平台。
   - “本机装了哪些扩展包”照旧显示（`RuntimeExtPackages`，来自安装记录，不是探测）。
   - 去掉基线徽标、工具检查、ext 状态、dev helpers、“Commands verified”。
4. **`skills.status`、Skills 页、`agent-session skill status`、`buckyos skill status`：**
   - 不跑探测，去掉运行时选择和“不可用 / 部分 / 就绪”。
   - 每份手册显示 scope、是否被关、`platforms`（声明了才显示），以及 `commands:` 里每个命令来自哪个扩展包、这个包是否已装。“已装”的依据是 Zone 的期望状态加各节点上报的安装记录：只靠种子装上的 ext-core 没有期望记录。
   - 标准层的命令不列；没有任何包提供的命令标“无扩展包提供”。
5. **`baseline.rs`：**
   - **删：** `EXTENDED_TOOLS` 和分级、`evaluate`、各级的 required 集合，以及 `EXTENDED_TOOLS` ↔ `ext-manifest.json` 的一致性测试。
   - **留：**
     - `STANDARD_TOOLS`：`install_entries` 布入口要用这份清单，`EXT_TOOLS_RESERVED_COMMANDS` 也照它，Skills 页也用它判断哪些命令不用列；
     - 诊断命令用到的 `resolve_probe` / `resolve_locally`；
     - 同文件里与检查无关的函数：`tool_cache_env`、`managed_tool_dirs`、`playwright_env`、`session_identity_env`、`run_host_entry`、`install_entries`。

### 2.4 C：提示词与手册

1. **运行时行：**
   - `runtime_line` / `runtime_entry` 去掉 baseline、ext、dev helpers、commands 这几段；保留 id、名字、connector、平台、可用性、桌面、flags、desc。
   - `<runtime>` 行和 `background.rs` 的 `commands_line` 去掉 “X environment”。
   - xllm 去掉 “Environment baseline”，Todo XML 去掉 `baseline=`。
2. **其它代码生成的文字：**
   - `commands_section` 删掉两段：缺命令提示、不可用列表。平台不符的手册不注入就是“看不到”，不再在提示词里列出。
   - `skill list` 的 `needs:` 标记（`skill_line`）改为只在声明了平台时显示 ` — platforms: macos`。
3. **Jarvis：**
   - `behaviors/skill_select_rule.inc`：
     - 第 5 行去掉 “what it needs”；
     - 第 7 行改成一句：标了 platforms 的手册只能在那些平台上用，只给放在这些平台的运行时上的 work（运行时行里有各自的平台）；
     - 第 8 行改为：点名了平台不符的手册、owner 关掉的手册（不在列表里）、只用于对话（`[ui]`）的手册，work 会被拒绝；
     - 删第 9 行。
   - 删 `analyze_intent.toml:87`；`plan_simple.toml:19` 的 `<runtimes>` 列说明里去掉 baseline。
   - 写手册的指引：
     - 不再声明 baseline；
     - 不鼓励平台相关的 skill，只有确实只能在某个平台上工作时才写 `platforms`；
     - 涉及 `skill_import.toml:26`、`skill_authoring/SKILL.md:5,31-34,39`、`skill_authoring/references/draft.md:24,26`、`goal_skills/self_improve_manuals/SKILL.md:30`。
   - 删去相关说法：`ui_core/references/sessions.md:26`、`opendan_agent_dev/references/authoring.md:48` 与 `references/sessions.md:2`、`buckyos_admin/references/runtimes.md:11,13` 与 `references/storage-tools.md:19-20`、`buckyos_app_dev/SKILL.md:26` 与 `references/page-tests.md:3`。
   - 19 份 `cmd_skills/*/SKILL.md` 删掉 `baseline:` 行；`test/skills_pikg_sample/skills/cmd_skills/hello/SKILL.md:6` 同样处理。
   - `browser/references/operations.md:28-35` 改写成：
     - 浏览器第一次在某个节点上用时会下载（约 200 MB），命令会等，期间打印进度；
     - 下载失败就如实告诉用户，下次再用会重新下载（连续失败时按提示的时间）；
     - `command not found` 说明这个运行时没有 ext-core。
4. **效果：** 规划类会话（plan_simple、goal、analyze_intent 都引入了 `skill_select_rule.inc`）的固定文字少约 1.5 KB，每个 `<runtimes>` 行也变短。更要紧的是，提示词里不再出现两种互相矛盾的环境说法。

### 2.5 D：在线项用时下载

1. **共用原语 `ensure_online_item`。** 从 `ensure_items` 提出来，放进 `buckyos-api` 的 `ext_tools_install/online.rs` 旁。行为：
   - 看记录：`ready` 直接返回路径；`downloading` 就等；`missing` / `failed`，而且没有比记录更新的未答请求时，发一次请求再等。请求怎么发由调用方给出。
   - 等待时每 2 秒看一次本机记录，就绪以本机记录为准；进度取 `downloaded_bytes / size_bytes`。如果是 Docker 在 VM 里的卷目标，本机记录看不到下载中途的进度，就改看节点上报。
   - 结束：`ready` 返回路径；`failed` 返回记录里的错误；请求 300 秒没人应答，就报“节点没有应答下载请求”。
   - 一次使用最多发一次请求。原语自己不下载，下载仍然只由 reconciler 做，它的单飞不变。
   - 本地模型运行时改用这个原语。它自己的 10 分钟重试间隔去掉，改由第 3 条统一管。
2. **谁可以发起（Q4：谁先用到谁发起，谁都可以）：**
   - `ext_tools.download` 只要求调用方是这个 Zone 里已登录的身份（用户、Agent、服务），不再按包的风险等级要 owner 密码。
   - 范围不变：只能请求该节点已装的包声明过的在线项（`online_request_nodes` 本来就只发给上报里有这一项的节点）。请求装不了新包。
   - 由此，任何已登录的身份都能让节点下载大的在线项（字体、模型引擎可达数 GB）。这是本条裁决允许的。
3. **连续失败的最小间隔（Q6）。** 放在 reconciler 里：只有它看得到所有请求和每次下载的结果。规则只此一处，按“节点 × 工具根 × 在线项”在内存里计数：
   - 第一次失败后，下一个请求立即重下。
   - 连续失败 n 次（n ≥ 2）后，距上次失败不足 min(2^(n−2) 分钟, 30 分钟) 的请求不下载，直接答复：把记录的 `request_ms` 更新为这个请求，状态仍是 `failed`，错误后面加上“已连续失败 n 次，HH:MM 之后才会再试”。
   - 下载成功后清零；node_daemon 重启也清零。
   - 手动下载（设置页、`buckyos ext-tools download`）同样按这条规则，最多等 30 分钟。
   - 计数只在内存里，记录格式 `buckyos.ext_tools.online/1` 不变。
4. **agent-browser：**
   - Agent Service 的 `browser.ensure` 遇到 `not_downloaded` 时，按原语的规则发请求，然后立刻返回 `downloading {downloaded_bytes, size_bytes}`，不在这次 RPC 里等。
   - agent-browser 客户端循环调用 `browser.ensure`，每 10 秒往 stderr 打一行进度，例如 `agent-browser: first use on this node: downloading the browser (ext-core online item chromium), 37% of 182 MB`。就绪后接着执行原来的命令。
   - 下载失败时退出 3，消息是记录里的失败原因（连续失败时带着下次重试的时间）。
   - 每次 kRPC 仍在 60 秒内返回。在 Agent 这边，shell 调用 25 秒后转成后台任务，输出尾部就是进度行；下完后命令继续执行。
   - `agent-browser status`：浏览器没下好时显示“第一次使用时下载”，不再显示“不可用”。
5. **`chromium` launcher 和 `page-render`：**
   - 涉及位置：`ext-core/build.sh:179-201` 的 POSIX 版 launcher、`:812-816` 的 Windows `.cmd` 版，以及 `page-render` 的 `runtime.mjs` 里的 `BROWSER_NOT_HERE`。
   - 找不到浏览器时先调用 `buckyos ext-tools ensure ext-core chromium`：这是 websdk 的新子命令，规则同原语，经 control-panel 请求，再轮询 `ext_tools.status`，进度打到 stderr。成功后接着运行，失败才退出 127 / 6。
6. **发版顺序：** agent-browser 客户端、launcher、page-render 都在 ext-core 包里，要一起发 ext-core 新版本。先发 ext-core，再在 buckyos 里提钉住的版本号。
7. **workflow：** `page.render`（`workflow/src/functions/media/page.rs:268-279`）遇到 `tools_missing` 时，核对它给 page-render 的超时能不能容下一次下载。容不下就调大，或者在这种情况下重新排队，不直接报失败。
8. **手动入口保留：** Desktop 设置和 Agent Browser 里的手动下载按钮保留，owner 仍可提前下载。

### 2.6 E：skill 包经 PIKG 依赖带上扩展包（另立 TODO）

owner 的方向（Q5）：
- 计划通过 PIKG 的依赖来做；
- 不做到单个 skill 里，否则 skill 的作者会对扩展包的结构强依赖。

要另立 TODO 回答的事：
- skill 包对扩展包的依赖写在 PIKG 的哪里。现在 `agent_skills` 子包不许带 deps，完整包要求自包含（§1.5）。扩展包之间的 `requires` 可以参考。
- 装 skill 包时怎么解析依赖、确认页怎么列出“将一并启用的扩展包”、走什么权限（与管理页勾选同一路径）。
- 卸载 skill 包时，扩展包怎么处理。
- Jarvis 自带的 skill 怎么表达依赖。它们随 Agent 模板分发，ext-core 由安装包播种。

本 TODO 里，skill 的 `commands:` 只用来在 Skills 页显示命令来自哪些包（§2.3 第 4 条），不参与任何检查，也不用来推出安装依赖。

### 2.7 兼容

AGENTS.md 的规矩是：ver0 已有的落盘格式或协议，改了能接受的写法，就要升版本、登记 `node_updater/readers.toml`、给出转换。本 TODO 不改任何一种格式能接受的写法，所以这些都不需要。

- **新代码写出的数据，旧格式本来就接受。** 要删的字段都带 `serde(default)`，空时不写出。已核对：
  - `RuntimeCaps.baseline` 是 `default = standard_baseline`；
  - `baseline_check`、`tools_check`、三处 `Option<RuntimeBaseline>`、`CmdSkill.missing_commands` 都是空时不写。
- **新代码读得了旧数据：**
  - `RuntimeCaps`、`CmdSkill`、`FrozenPrompt` 不拒未知字段，旧数据里的这些字段读入后忽略。
  - `OwnerAgentsPolicy`（节点设置）、`ExecutorProfile`（执行器记录）、`ExecutorRuntimeInfo`（执行器 describe 协议）拒绝未知字段：`baseline` 留在结构里，照旧接受，不再写出，也不再读来做判断。
  - kRPC `node.owner_agents_set` 照旧接受 `baseline` 参数，忽略它。
- **不升版本，不加转换：**
  - 不升 `RUNTIME_RECORD_VERSION`，不加 node_updater 转换。
  - 实施时跑 node_updater 现有 reader 的测试，确认新代码能读 ver0 数据；发布前复核 `readers.toml` 时记一笔。
  - 如果核对发现哪种格式不满足上面两条，就按 AGENTS.md 升版本、加转换。
- **已冻结的会话：** 旧会话当初因 baseline 被排除的手册，不补注入。
- **旧的或第三方的 skill：** `baseline:` 行读到就忽略；websdk 的 `skill_lint` 不再校验它，`platforms` 照旧校验。

### 2.8 文档

- **`design/opendan/OpenDAN Agent-Session-Runtime.md`：** 整篇讲的就是这套机制。§3–§5 重写为：命令来自核心与扩展包，用的时候才判断，在线项用时下载，`platforms` 是唯一的静态声明。
- **要同步改的其它设计文档：**
  - `design/opendan/protocol/Agent State Protocol.md:384-386`
  - `design/opendan/protocol/Session Directory Protocol.md:101,454`
  - `design/opendan/Agent TodoList.md:57,103`
  - `design/sdk/OpenDAN_Agent_Dev_Guide.md:82-88`
  - `design/llm_context/AgentRuntime 设计.md`
  - `design/llm_context/agent_tool/OpenDAN AgentTool 开发指南.md:43`
  - `design/app_service/paios容器需求.md:265-270,290`；§6.4 在线项的触发规则 `:337` 加上用时请求和连续失败的间隔
  - `design/workflow/media tool baseline.md:99`
  - `design/llm_context/LLM Understand Media.md`
  - `design/pikg/format.md:231`
- **对外文档：** 只改中文稿 `doc/zh_CN/xllm-cmd-skills.md`、`doc/zh_CN/xllm-agent-runtime.md`、`doc/zh_CN/glossary.md`、`sdk/zh_CN/app-skills.md`。译文按 `harness/SKILLS/doc-translate/` 重新生成（`python3 src/tools/doc_translations.py check` 会列出来）。
- **`AGENTS.md`：**
  - cmd_skills 一节的 front matter 字段去掉 `baseline`；
  - paios 一节讲在线项的那段，“失败不自动重试，手工触发用 …”改为用时请求、连续失败有间隔。
- **notepads：** 在“取代的裁决”列出的几处加注。

## 3. 任务

按提交顺序排列。

1. **websdk：**
   - `skill_lint.ts` 不再校验 `baseline`；
   - `skill.ts` 的 `skill status` 按 §2.3 第 4 条改，去掉 `--runtime`；
   - `runtime.ts` 去掉 `baseline=`；
   - 新增 `ext_tools.ts` 的 `ensure` 子命令（§2.5 第 5 条）。
   - 先推 websdk，再同步 `src/rootfs/libexec/buckyos-tool/cli/modules/`。
2. **buckyos-api / node_executor / control_panel：**
   - `RuntimeBaseline` 及字段按 §2.2 第 1、4、5 条和 §2.7 处理；
   - `ext_tools.download` 的权限按 §2.5 第 2 条改；
   - `ensure_online_item` 原语加单测：`ready` / `downloading` / `missing` / `failed` / 无应答，以及一次使用只请求一次。
3. **node_daemon：**
   - reconciler 加连续失败的间隔（§2.5 第 3 条），单测覆盖：第一次失败后立即重下、间隔内的请求直接答复、间隔过后重下、成功清零。
   - 本地模型运行时改用 `ensure_online_item`，去掉它自己的重试间隔。
4. **lib_opendan / agent_tool / opendan：**
   - §2.2 第 2、3、6–9 条，§2.3，§2.4 第 1、2 条；
   - Agent Service 的 `browser.ensure`（§2.5 第 4 条）；
   - OpenDAN web 的 Skills 页与 runtime 页（§2.3 第 3、4 条）。
5. **Desktop：** 设置页按 §2.2 第 5 条改；`i18n/settings.ts`（中、英）和 `i18n/locales/*.json`（另外 8 种语言）同步删键。
6. **Jarvis 文字和手册：** §2.4 第 3 条。
7. **ext-core：**
   - agent-browser 客户端循环、chromium launcher（POSIX 和 Windows）、page-render（§2.5 第 4、5 条）；
   - 发新版本（tag 推上去后，Release 那步可能 403，需要手工建），再在 buckyos 里提钉住的版本号。
8. **workflow：** `page.render` 的超时核对（§2.5 第 7 条）。
9. **测试与生成物：**
   - 删掉或改写 §1.2 涉及的测试：
     - `lib_opendan`：`baseline.rs` 的分级测试、`skills_command_tests.rs`、`tests/session_runtime.rs` 的 `cmd_skills_follow_the_session_runtimes_declared_baseline`（改成只测平台）、`tests/runtimes.rs`、`tests/xagent_cli.rs` 的 `runtime_baseline_*`；
     - `agent_tool`：`runtime/tests.rs:785-822`；
     - `node_executor`：`tests/host_ext_tools.rs`；
     - `control_panel`：`agent_runtimes.rs`、`agent_mgr.rs` 的相关用例；
     - e2e：OpenDAN web 的 `skills.spec.ts`、`home.spec.ts`，Desktop 的 `settings.spec.ts`、`agent-setup.spec.ts`。
   - 加测试：
     - 带旧 `baseline` 字段的节点策略、执行器记录、describe、运行时记录、会话配置都能读；
     - `platforms` 不符时不注入、派发拒绝。
   - 用 `lib_opendan/examples/fixtures.rs` 重新生成 `test/opendan/schema` 和 fixtures；更新 `llm_context/tests/vectors/prompt_assembly.json`。
10. **文档：** §2.8。
11. **另立 E 的 TODO：** §2.6。

## 4. 验收

1. **测试全过：**
   - Rust：`cargo test -p libopendan --no-fail-fast -- --test-threads=1`，以及 `-p opendan`、`-p agent_tool`、`-p buckyos-api`、`-p node_executor`、`-p node_daemon`、`-p control_panel`、`-p node_updater`。
   - e2e：OpenDAN web、Desktop 的相关用例；websdk 测试。
   - 对照 HEAD 的基线失败清单：只允许原有的失败。
2. **提示词里不再有环境说法：** `prompt_assembly.json` 和规划会话的实际系统提示里，不再出现 `baseline`、`extended environment`、`ext:`、“Not available on this session's runtime”。对同一个规划请求比较改动前后的系统提示字节数，记进实施记录。
3. **回放 lucy 的场景：** 在原生 Agent Service 的 Zone 上（Apple Silicon 测试 Mac 的开发 Zone），让规划会话派发一个 `--runtime private --skill browser` 的 Todo。预期它直接启动，work 会话的系统提示里有 browser 手册。
4. **平台：** 装一份 `platforms: windows` 的测试手册。预期：Linux 运行时上的会话不注入它；点名它的 Todo 被拒，理由只讲平台；`skill list` 显示 `platforms: windows`。
5. **按需下载：**
   - **准备：** 删掉节点上的 `tools/online/chromium*`，或者换成一个还没下载的版本。用一个只靠种子装了 ext-core 的 Zone。
   - **首次使用：** 在 work 会话里第一次执行 `agent-browser open <url>`。预期不要 owner 密码，只发一次请求；shell 调用转成后台任务后，输出尾部是进度行；下完后页面照常打开。
   - **并发：** 两个会话同时用，节点只下载一次。
   - **失败与间隔：** 断网，或把下载源指到一个不可达的地址，然后连续使用几次。
     - 第一次失败，报出原因，退出码 3。
     - 紧接着第二次使用会重下，再失败。
     - 第三次在间隔内：立即得到上次的失败和下次重试的时间，节点不发起下载。
     - 恢复网络、过了间隔后再用一次：重新下载并成功。
   - `chromium --version` 和 `page-render` 按同样的步骤验证。
6. **兼容：** 在 VM 300–303 的 ver0 环境上，先在设置里给节点和设备声明 baseline，并跑一个冻结了手册的会话，然后升级到新版本。预期：
   - 节点策略、设备、运行时记录、旧会话都能正常读出，界面不报错；
   - 用旧版执行器的节点照常 describe。

## 5. 不做（以及不加的机制）

- **不为“包没装”加垫片或额外提示。** `command not found` 就是如实的结果。真正用到的手册（browser）里已经写了该怎么办。
- **用时不启用整个扩展包。** 包只通过管理员勾选、安装包种子进来；随 skill 包带上扩展包是 E，另立 TODO。
- **reconciler 只加连续失败的间隔。** 仍然只有它下载；单飞、状态机、`auto` 项只自动下一次，这些都不变。按需下载只是“发请求并等待”。
- **不改运行时可用性探测。**
- **不改格式，不做数据迁移。** 旧字段读入后忽略（§2.7）。
- **手动下载入口不变**，只是同样受连续失败的间隔约束。
- **不给 skill 加新字段，也不在单个 skill 里写依赖的扩展包。**

## 6. 顺带发现，不在本 TODO

1. `online_begin` 不加锁，而且会清掉该项的 staging（`buckyos-api/src/ext_tools_install/online.rs:387-411`）。现在只有 reconciler 下载，所以没问题，本方案也保持这一点。以后如果出现第二个下载方，两边会互相踩。
2. 下面几处与事实不符，会随本 TODO 一起删改：
   - `skill_select_rule.inc:9` 提到的 `installed on:`，没有任何代码输出它；
   - `analyze_intent.toml:87` 说 `<runtime>` 里写着 baseline，其实没有；
   - `OpenDAN Agent-Session-Runtime.md` §5 还写着已经删掉的 `AgentSettings.runtimes[id].baseline`。

## 7. 裁决（2026-12-10 owner）

| # | 问题 | 当时的建议 | owner 答复 |
| --- | --- | --- | --- |
| Q1 | skill 的 `platforms` 怎么处理 | 和 `baseline` 一样删去：字段读入即忽略，不过滤也不拒绝。备选：保留为“能不能看到”的过滤 | 我们不鼓励平台相关的skill，不过在skill中增加一个platforms 我觉得可以。 |
| Q2 | Skills 页和 `skill status` 显示什么 | 去掉按运行时显示的“不可用 / 部分 / 就绪”和运行时选择；改成显示命令来自哪些扩展包、这些包是否已启用，不跑探测 | 按你的建议 |
| Q3 | 运行时的工具检查还留不留 | 不再自动做；只留 `xagent runtime check` 作诊断，不存记录、不进提示词；Check 按钮只探测可达性和平台；删 `xagent runtime baseline` | 按你的建议 |
| Q4 | 按需下载的请求，谁可以发、要不要密码 | 已装包里有命令 `needs` 的在线项，请求不算包变更，Agent、Agent Service 发起都不要密码；其它在线项按现规则 | 第一次使用的人发起。谁都可以发起 |
| Q5 | E 是否在本 TODO 里做；依赖怎么得出 | 做，排在 A–D 之后；依赖沿用 `commands → provides` 反推，不给 skill PIKG 加显式依赖 | 计划通过pikg的依赖来做。不用做到单个skill里（这会让skill的作者对ext-tool的结构强依赖） |
| Q6 | 下载失败后什么时候再试 | 每次使用都可以重新请求一次，不设最小间隔；本地模型运行时保留 10 分钟间隔 | 每次都试用，但是连续失败后要有最小间隔 |

落实，以及我对答复的理解（理解不对请直接改）：

- **Q1：**
  - 保留 `platforms` 字段和现有的平台处理：不注入，派发时拒绝。
  - 不再在提示词里列出平台不符的手册：看不到就是不可用。
  - 写手册的指引写明“不鼓励”。
  - 落在 §2.1、§2.2 第 2、7、8 条、§2.4。
- **Q2、Q3：** 按建议，落在 §2.3。
- **Q4：**
  - “谁都可以发起”理解为 Zone 里任何已登录的身份，不按包风险要密码。
  - 范围是该节点已装的包声明的全部在线项，不只限于被命令 `needs` 的那些。
  - 落在 §2.5 第 2 条。
- **Q5：**
  - 方向改为 PIKG 的包级依赖，`commands:` 不再用来推安装依赖。
  - 这要先定 PIKG 格式（现在 skill 包不许带依赖），所以从本 TODO 拆出去另立，不在 A–D 之后接着做。
  - 落在 §2.6。
- **Q6：**
  - 间隔放在 reconciler，在内存里计数：第一次失败后立即可重试；之后按 1、2、4…分钟加倍，最长 30 分钟。
  - 手动下载也受约束；本地模型运行时改用同一条规则。
  - 落在 §2.5 第 3 条。
