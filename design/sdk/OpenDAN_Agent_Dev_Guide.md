# OpenDAN Agent 开发指南

面向 Agent、Behavior、Skill 和运行环境的开发者。本文规定能力扩展的设计目标，可以领先现有实现；标为“当前实现”的内容以 2026-10-11 的仓库源码为准，实现差距见 §6。

核心原则：**尽量让所有 Agent 能力扩展都表现为 CLI 环境的扩展，保持模型可见的 tool 定义、action 协议和公共 system prompt 前缀稳定。**

## 1. 稳定模型接口，通过 CLI 扩展能力

### 1.1 为什么同时限制 tool 和 action 的变化

原生 function-call tool 的名称、参数 schema、description、排列顺序，以及 action 的标签、参数表达和用法说明，都会参与模型输入的构造。频繁增删或重写这些内容会改变可缓存的前缀。Action 还依赖提示词中的 XML 用法，扩展时需要同步维护提示词和解析约定。

因此，原生 tool 有参数 API 支持，也不意味着它适合作为日常能力扩展入口。设计目标是：

- tool 和 action 都作为少量、稳定的协议入口维护；新增业务能力默认不增加 tool 或 action。
- 新能力通过安装 CLI、增加子命令、提供脚本或连接后端服务进入执行环境。
- 能力发现和详细用法通过 CLI 查询、`--help`、Skill 文档按需读取，作为当前上下文的增量信息返回。
- 新增 CLI、Skill、MCP 服务或可调用 behavior，不自动重建 tool/action 定义，也不把完整能力清单重新写入公共 system prompt。
- 保持已有稳定入口也是目标；CLI 化不要求为了统一形式反复删改已经稳定的 tool/action 集合。

**只把 tool schema 改写成 system prompt 里的 CLI 手册，仍然会改变公共前缀。** 需要一并稳定工具定义和公共提示词，把动态发现结果留在运行中的消息里。不同任务或 behavior 所需的正文可以变化，但能力扩展不应附带重写公共协议。这里的目标是减少无谓的前缀变化，不承诺具体模型或 provider 的 cache 命中率。

### 1.2 各层职责

| 层级 | 负责什么 | 能力扩展方式 |
|---|---|---|
| tool / action 协议 | 模型如何请求执行、传递内容、接收结果 | 少量固定入口，作为协议变更管理 |
| CLI 环境 | 当前执行环境中有哪些命令及其用法 | PATH、命令、子命令、脚本、服务客户端 |
| Skill | 何时使用能力、工作流程、领域知识 | 按需读取说明和资源，调用 CLI |
| Behavior | 当前目标、决策规则、上下文切换方式 | 调整任务编排，不自动扩张工具集合 |
| runtime / 宿主 | 执行、授权、task、状态提交和恢复 | 提供稳定的执行与控制接口 |

工具列表的稳定性不代替权限控制。命令能否执行、能访问哪些资源，应由 runtime、命令后端和宿主校验；拒绝结果通过稳定的结果协议返回。不同权限环境可以使用预先定义的固定接口集合，不应因某个 Skill 的加载临时增删模型工具。

## 2. CLI 能力的开发约定

### 2.1 命令入口与发现

一个新能力应优先提供可独立调用的命令或已有 CLI 的子命令，并提供简短帮助、明确参数和退出码。命令由实际执行环境提供；不能只把命令名写进提示词而没有可执行入口。

公共提示词只需要说明稳定的执行入口和能力发现方式。动态命令目录、可用 behavior 列表、服务清单和详细参数，通过命令查询或读取文件获得。本文不规定新的发现命令名，具体命令及其可用性由实现提供。

MCP 和进程内 host tool 也遵循同一方向：优先由 CLI 客户端或宿主代理访问后端能力。外部服务增加一个方法，不应自动让模型请求增加一个 function-call 定义或 XML action。

### 2.2 输入、输出和宿主桥接

- 大段文本通过 stdin 或文件传入，避免把复杂内容全部塞进 argv。`write_file` 的 `--content-stdin`、`edit_file` 的 `--new-string-stdin` 已提供这种入口。
- 面向 Agent 的结构化结果遵循 [AgentToolResult 协议](../llm_context/agent_tool/agent_tool_result_protocol.md)，保留成功、失败、task ID 和等待状态；诊断信息写 stderr。
- 普通命令可以输出文本。需要让宿主解释结构化结果的命令，stdout 应只包含协议约定的结果，不能混入日志。
- 需要当前 run 的内存状态或控制权时，通过宿主桥接访问。CLI 是接口形态，不要求所有后端状态都存在于 CLI 子进程中。
- 桥接必须保留调用所属的 run、call 身份，以及存在时的 Session 身份；由拥有状态的执行器校验请求、提交变更和处理恢复，CLI 不直接改写驱动者持锁维护的状态。

当前 `shell` 已支持识别简单命令 stdout 中的 `AgentToolResult` 并转发；含管道等 shell 运算符的复合命令不走同一结构化直传路径。依赖 `pending` + `task_id`（工作转成 task，由 runtime 在等待预算内等、到期返回“仍在运行”）等控制语义时，应使用直接的 CLI 调用，见 [ShellTool 实现](../../src/frame/agent_tool/src/llm_bash.rs)。shell 命令的环境里有 `XLLM_RUN_ID` / `XLLM_CALL_ID`，命令可以用它们导出幂等键，同一次调用重跑时找回已创建的任务而不是再建一个。

### 2.3 访问 BuckyOS 的工具：TypeScript + buckyos-websdk

访问 BuckyOS 的新工具优先用 TypeScript 基于 buckyos-websdk 编写（Deno 运行），源码随 runtime 交给 Agent：Agent 读工具源码就学会了怎么调 BuckyOS，可以在此基础上写派生脚本组合能力，比只读手册或用管道串 CLI 更可控。不优先新增 Rust `agent_tool` 子命令或 shell 薄包装。落点分工：

| 工具类型 | 落点 | 运行时可读位置（aios 容器） |
|---|---|---|
| 人也会用的系统、App、发布、Agent 管理命令 | websdk `cli/modules/*.ts`（`buckyos` 命令，唯一源码真相源） | `/opt/buckyos/libexec/buckyos-tool/cli/`（宿主同版本只读挂载），SDK 类型 `dist/node.d.ts` |
| Agent 专用的配方类工具（AIGC、媒体合成等） | `src/tools/buckyos-agent`（每个命令是 6 步配方，`commands/gen_image.ts` 是范本） | 容器：`/opt/buckyos/bin/opendan/buckyos-agent/`，`deno.json` 的 `buckyos` 指向挂载的 SDK；宿主节点：`$BUCKYOS_ROOT/libexec/buckyos-agent/`，由 `bin/agent-tools/` 下的 `opendan` 入口用 Tool 自带的 Deno 运行 |
| 手册要用、标准层没有的命令 | 做成扩展包（`app_type = ext_tools` 的 pikg）；skill 是纯文本，不带命令也不带安装脚本，只在 `commands` 里写命令名 | 节点的 `$BUCKYOS_ROOT/tools`，由 node_daemon 按 Zone 的期望状态安装（`buckyos ext-tools`） |

xllm 等 runtime 层能力保留 Rust 实现。Agent 派生的脚本写到 `$OPENDAN_AGENT_ROOT/tools/`（在 PATH 上、长期保留）或当前 Session 目录（一次性），TS 脚本用 `deno run --config <安装态 deno.json>` 复用 SDK 映射，不改只读安装副本。命令能被发现不代表当前身份有权限或 provider 支持；手册要说明真实的拒绝 / 不支持结果。

### 2.4 skills：work / ui / plan / goal

skill 分四类，都是 `<目录>/<name>/SKILL.md` 加可选的 `references/`（按需 `read`，不进系统提示）。直接放在 `cmd_skills/` 下的单个 `.md` 文件不是 skill。

| 类别 | 位置 | 读者 | 怎么用上 |
|---|---|---|---|
| work skill | `cmd_skills/<name>/SKILL.md`，`scope: work`（缺省） | Work Session（`work_simple` / `explore`） | 创建者点名（`create-worksession --cmd-skill`、Todo 的 `--skill`），正文整篇冻结进 `## Commands` |
| ui skill | `cmd_skills/<name>/SKILL.md`，`scope: ui` 或 `ui, work` | UI / 群聊 Session | owner 定的 UI 集合（缺省 `agent.toml [session.<class>] default_cmd_skills`），Session 创建时冻结 |
| plan skill | `plan_skills/<name>/SKILL.md` | `plan_simple` | plan 在首轮分析时 `skill list --kind plan` 后按需 `read`，最多 2 份；不进系统提示，不能被 `--cmd-skill` 点名 |
| goal skill | `goal_skills/<name>/SKILL.md` | Goal Session | Goal 自己登记的方法引用 |

对外的 kind 是 `work | plan | goal`（`skill list --kind`、kRPC、`skills_state.json` 的 key 前缀）；ui skill 的 kind 也是 `work`，靠 `scope` 区分。目录名 `cmd_skills/`、参数 `--cmd-skill` / `todo add --skill`、配置键 `default_cmd_skills` 保持原名。

work skill 是一类事的命令手册，纯文本（`SKILL.md` 加可选的 `references/`），安装就是复制。它是捷径不是规定：手册写“可以这样做、这样做更快更稳”，Agent 有更合适的做法时可以不用。plan skill 是拆解、排序、验收一类目标的方法，不写具体命令，也不点名具体的 work skill（写“这一步交给带 X 类手册的 Todo”）。

- front matter：`name` / `description` / `requires` / `commands` / `scope` / `baseline` / `platforms`，一行一个。`description` 同时写“做什么”和“何时用”，选择方只看它。`commands: ffmpeg, ffprobe` 只写手册依赖的命令名（shell 内建、标准层命令不写）：系统据此告诉 owner 缺什么、启用哪个扩展包能补上（`buckyos skill status`、`agent-session skill status`），缺命令不阻止安装或使用，用户自己装的同名命令同样算有。`scope` 只有 work skill 能写，取 `work`（缺省）/ `ui` / `ui, work`。plan / goal skill 写 `scope` 或 `commands` 是错误。`requires` 是给人读的说明。
- 适用环境：`baseline: standard | extended`（缺省 standard）说明手册在哪种 session-runtime 上有效——standard 只用标准环境的命令（清单见 `xagent runtime baseline`：`agent-session`、`llm_understand_media`、`agent_tool xllm`、`xagent`、`buckyos`、`aicc-tool` 及其媒体命令），用到 ffmpeg、ImageMagick 等扩展工具（`xagent runtime baseline --level extended`）的写 `extended`，构建工具链等清单外的依赖也写 `extended` 并在正文说明；`platforms: linux, macos, windows`（逗号分隔，缺省全部）。这些字段不是固定词时安装被拒。
- 选择：Work 的手册在创建时选定，最多 8 个，由意图分析、Goal、plan session 从 `agent-session skill list --kind work --scope work` 中挑选；三处的选择规则是同一段 `behaviors/skill_select_rule.inc`，创建 work session 时要给全什么（任务与报告内容、runtime 与 workspace、手册）是同一段 `behaviors/work_request_rule.inc`。`work_simple` / `explore` 的子 Work 未指定时继承父 Work 的选择。`plan_simple` 声明了 `[capabilities] cmd_skills = "candidates"`：给它的 `--cmd-skill` 不冻结，只在首个输入里以 `<skill_candidates>` 列出（`- name: description`），它创建的 Todo 不继承任何手册，只拿 `todo add --skill` 点名的。Work 不能点名 `scope: ui` 的手册；对话只取 scope 含 `ui` 的。
- 生效：Session 创建冻结手册时按其 session-runtime 声明的基线与平台过滤（Workspace 的 runtime 不参与）；不满足的手册不注入，在 `## Commands` 末尾列出原因。Work / Todo 显式点名的手册不满足、已被禁用或只属于对话时拒绝创建（Todo 进入 blocked 并记下原因）；继承来的在子 Session 的 runtime 上重新解析。容器声明为 extended，节点 runtime 由 owner 在 Agent 设置里声明（缺省 standard）。
- 装配：选中的手册按顺序整篇进入系统段末尾的 `## Commands`，随 Session 冻结；运行中不切换、不追加，安装 / 更新 / 禁用 / 删除只影响之后创建的 Session。
- 安装、删除、禁用和 UI 集合只归 owner：Agent 的 Skills 页（OpenDAN WebUI），或 `buckyos skill install|remove|uninstall|disable|enable --agent <agent_id>`（`uninstall <AppId>` 删掉一个包带来的全部 skill）、`buckyos skill ui-add|ui-remove|ui-list|ui-reset --agent <agent_id>`。`buckyos skill install` 的来源是 `.pikg`、目录（作者试用）、URL 或 `--draft <slug>`（`did:` 和 Catalog 名字会被拒绝）；安装前给出风险清单并要求确认。从包文件安装还要求 Zone 管理员；Desktop 上打开 `.pikg` 进系统的安装对话框（[PIKG 类型登记表](../pikg/types.md) §2）。禁用的 skill 不出现在 `skill list`（`--all` 除外），被点名时拒绝。安装记录在 `.meta/skills.json`，状态（禁用、UI 集合、使用计数、安装落点）在 `.meta/skills_state.json`；Agent 模板升级不覆盖、不删除已安装的 skill。Agent 模板也可以在自己的 PIKG 里带 `agent_skills` 子包，随模板同步。
- Agent 一侧只有 `agent-session skill list [--kind work|plan|goal] [--scope ui|work] [--all] [--stats] [--json]`、`skill status [--runtime <id>]`、`skill revise <name> --file <新 SKILL.md> --reason <原因>` 和 `skill add <name> --file <SKILL.md> --reason <原因>`。`add` 只给内置 Goal `self_improve` 的 Goal Session 和它派的 Work 用：装上它为自己做的工具写的手册（来源 `local`，只允许 `scope: work`，校验同安装）。`revise` 只改来源为 `local` / `imported` 的手册的正文与 `description`，旧文本留在 `<目录>/<name>/revisions/<ms>.md`；改 `scope` / `commands` / `baseline` / `platforms`，或改来源为 `package` / `installed` 的手册，都要走草稿。用户要求安装或删除时，Agent 告诉用户到 Skills 页或用 `buckyos skill install <source> --agent <agent_id>`，不代为执行；用户要把手册加进对话时同样只给出 `buckyos skill ui-add <name> --agent <agent_id>`。
- 草稿：除上面的 `skill add` 外，Agent 产出的 skill 一律是 `$OPENDAN_AGENT_ROOT/skills_drafts/<slug>/`，布局同 skill 包，外加 `draft.json`（来源与摘要、拆分说明、命令核验结果、风险说明）。来源有两个：`skill_import` 行为（owner 用 `buckyos skill import` 或 Skills 页交来的文本落在 `skills_drafts/.inbox/<id>/source.md`；对话里用户说“把这段做成 skill”时由意图分析创建同样的 Work，带手册 `skill_authoring`），以及内置 Goal `self_improve` 的手册职责（`agent.toml [session.goal.self_improve]`，按 `skills_state.json` 的使用记录读近期 Work，修正手册、提炼新手册、建议禁用；owner 在 Skills 页逐项开关职责）。owner 在 Skills 页查看后确认安装，或 `buckyos skill install --draft <slug> --agent <agent_id>`；装上的草稿来源记为 `imported`。
- 使用记录由宿主在冻结时计数（`usage["work:<name>"]`，没有手册的 Work 记在 `usage["none"]`），report 不带 skill 字段。
- 编写与发行：见 [Skills](../../sdk/zh_CN/app-skills.md)。
- 维护：手册是对应功能的交付物，改 CLI / 协议 / 运行路径时同步更新，见仓库根 `AGENTS.md` 的“cmd_skills 联动维护”。

## 3. xllm 是最小可用层

### 3.1 独立 xllm 应具备的能力

用户可以只使用 xllm 推进一个 LLM context，不创建 OpenDAN Session。CLI 优先的能力体系必须从这一层成立：

- 执行命令、读取和写入文件。
- 启动长命令，并取得 task ID。
- 查询、等待和取消当前 runtime 管理的 task。
- 按需发现执行环境中的命令和用法。

这些能力不应以 `agent-session`、libopendan 的 Session runner（`runner::drive`）或在线 BuckyOS task-mgr 为前提。需要上层状态的 CLI 可以依赖对应宿主，但通用 runtime task 的 CLI 入口应由 xllm/runtime 层提供。

### 3.2 当前 wait_task 的语义

**当前实现：独立 xllm 已允许模型调用 `wait_task`。** loop 里不等待，任何等待都是 task：工具在调用内只等 runtime 的等待预算（`.llm_context` 的 `runtime.task_wait_ms`，缺省 30 秒、上限 30 分钟），到期仍未完成就返回一条普通结果“task X 仍在运行”。启用工具、选择内置 `bash` 组且预算小于 shell 命令超时（`timeout_ms`）时，会同时注册 `wait_task`、`get_task_state`、`cancel_task`。

| 情况 | 行为 |
|---|---|
| `shell` 命令在等待预算内完成 | 直接返回结果 |
| 等待到期，命令仍未完成（有 task 管理器时） | 命令转成 task，返回 task ID 和已有输出，模型可继续查询或等待 |
| 等待预算不小于命令超时 | shell 在调用内等命令结束，不注册 task 工具 |
| 独立 xllm 调用 `wait_task` | 默认等 30 秒，单次工具内等待上限 30 分钟，同时受 run deadline 和打断约束；完成则返回结果，否则返回当时状态 |
| 独立 xllm 的模型停下时 task 仍在运行 | run 停为 `paused`；`xllm --resume [--run <id>] [message]` 把消息作为新输入注入同一快照并续跑 |
| 在 Agent Session 中 | 结果的提示说明 task 的结束会作为输入回来、不必等待；Session 在 loop 之外跟进 task，结束时以 `<<task_result>>` 输入交回同一个 run（[Session Input Protocol](<../opendan/protocol/Session Input Protocol.md>) §9） |

调用内等待与 Session 在 loop 之外跟进是两个层次。独立 xllm 无须依赖上层 Session 就能等待 task；支持等待也不自动承诺 task 在执行器退出后继续运行或可恢复。对 `wait_task` 而言，等待到期或取消等待不等于取消 task；停止任务应通过显式取消请求完成，不支持取消时应明确返回这一结果。

### 3.3 task 能力 CLI 化的目标

目标是让模型通过稳定的 shell 入口调用任务命令。**已实现**（2026-10-17，[先行 TODO](../../notepads/done/llm-context-chat-prompt-prereq-todo.md) P3）：在 Agent Session 中是

```xml
<actions>
  <shell>agent-session task state local:shell:example</shell>
  <shell>agent-session task wait local:shell:example --wait-ms 25000</shell>
</actions>
```

（还有 `agent-session task cancel <id>`）。run 的 task CLI 桥（`agent_tool::task_bridge`）在 Unix socket 上服务本 run 的 task resolver，端点经 `XLLM_TASK_ENDPOINT` 传给命令，结果文本与 task 工具逐字一致；内置组 `bash_core` 在宿主给出 `XllmDeps.task_cli` 时不再带三个 task 工具。独立 xllm 没有这个命令，仍用 `bash` 组的 task 工具。

命令必须连接当前 xllm/runtime 的同一个 task resolver，复用状态、输出、等待和取消语义。不能简单把 `get_task_state` 别名到现有 `check_task`：后者查询 BuckyOS task-mgr，不覆盖当前 runtime 的 `local:` task；现有同名 CLI `cancel_task` 也有这一差别。

libopendan 的 Session runner 可以为这个基础层增加宿主任务解析、在 loop 之外跟进 task（结束作为输入交回）和持久恢复。桥接入口不应反向要求独立 xllm 先创建 Session。

实现 CLI 入口并验证等价性之后，再安排模型工具/action 集合的一次性收敛；不能先移除 task 工具而让长命令失去跟进入口。

## 4. 宿主控制能力如何 CLI 化

“依赖宿主内存”不是无法 CLI 化的理由。当前没有发现必须随业务增长而新增 tool/action 的内置能力；需要单独设计的是执行入口、结果协议和当前上下文的控制语义。

| 能力 | CLI 化后仍须保留的语义 | 当前边界 |
|---|---|---|
| runtime task 查询、等待、取消 | 同一 resolver、task 身份、等待上限、打断与结果读取 | 模型已有工具；缺少等价 CLI 桥 |
| `report` / `<report end="true">` | 提交报告、固化产物；最终报告还需校验未完成工作、完成当前上下文并停止执行后续调用 | 没有提交当前 run 报告的 CLI；写出 `report.md` 不等于提交 |
| `call_behavior` | 当前 Session 内的子 context 调用栈、fork 历史、调用身份、登记后在本段结束时交接、结果以 `<process_result>` 输入交回 | 没有等价 CLI；`create-worksession` 创建独立子 Session，不能替代 fork / create_sub_context |
| `next_behavior` / `WAIT_USER_MSG` | 在规定的提交点切换、等待或关闭 Turn，遵循当前 Session 策略 | 当前属于回复协议字段，没有等价 CLI |
| MCP / 自定义 host tool | 后端调用、错误和结果语义；需要时关联当前 run | 默认 CLI 尚无通用动态接入桥 |

顶层 Work 配置 `completion=explicit_report` 时，最终报告必须声明结局。原生工具用 `report({report: "测试通过", is_end: true, outcome: "succeeded"})`，XML 用 `<report end="true" outcome="succeeded">测试通过</report>`。执行或验收失败用 `failed`，缺必要前提用 `blocked`。这两种结局都会阻止依赖该 Todo 的工作启动。

`report` 和 `next_behavior` 不只是普通业务动作：前者同时有原生 tool 和回复字段形式，后者是回复控制字段。可以设计 CLI 提交控制请求，但应由宿主确认和执行；普通 stdout 文本不能被当作已经完成提交或切换。

控制请求还需定义幂等、checkpoint、恢复和同一批次中后续调用的处理。本文不新增控制命令名称，也不要求立即撤掉现有稳定控制协议。

子 Session 不需要等：它的结束（或需要回答）作为下一条输入回来（`agent-session wait` 与 `create-worksession --wait` 已删除）。向用户提问是可复用的例子：websdk 的 `ask_user`（`src/tools/buckyos-agent/commands/ask_user.ts`）发一条 `input` 通知，返回该通知任务的 pending 结果，回答就是任务结果。因此，“需要等待”本身也不构成 CLI 化障碍：等待就是一个 task。见 [xagent 实现](../../src/frame/lib_opendan/src/bin/xagent.rs)。

## 5. 当前配置：用于理解存量实现

本节记录当前配置语义，不把“每个 behavior 动态组装不同工具集”作为能力扩展目标。

### 5.1 Behavior 的 capabilities

```toml
[prompt]
mode = "behavior"

[capabilities]
tool_whitelist = []
action_whitelist = ["group:bash"]
```

Jarvis 已不再有 behavior loop 的 Session（2026-11-02 删除 `plan` / `do`）：Work 的缺省 behavior 是 `plan_simple`（原生 function call，`tool_whitelist = ["group:bash", "report"]`、`call_intent = true`、`workspace = "read_only"`），其 Todo 由 `work_simple` / `explore` 的 work session 执行；Agent 的基础 `[llm_context.tools]` 设置 `enabled = true`。上面的 `mode = "behavior"` 写法仍被支持，用于理解 behavior loop 的配置。

| 字段或写法 | 当前含义 |
|---|---|
| `tool_whitelist` | 映射到 `.llm_context` 的 `tools.tools`，作为原生 function call 暴露 |
| `action_whitelist` | 映射到 `tools.actions`，作为 behavior XML action 暴露 |
| 不写某个 whitelist | 保留 Session 中对应的基础配置 |
| 显式 `[]` | 清空对应列表，不补回默认组 |
| `group:bash` | 唯一内置组：`shell`、`read_file`、`write_file`、`edit_file`；等待预算小于命令超时时另加三个 task 工具 |
| 普通名称 | 查询宿主注册的具名工具，不是在内置组中挑选同名成员 |
| `call_intent = true` | 只用于 function_call：宿主给每个原生函数的 schema 加 required 的 `intent`，执行前校验（缺失 / 空白 / 非字符串 → 可修正错误，调用不执行），交给工具前去掉，原始参数保留在快照与 worklog；Jarvis `plan_simple` 使用 |
| `workspace = "read_only"` | 以它为入口的 Session 只读 Workspace：绑定为只读、不取写者租约、不阻挡写它的子 Session；文件工具本来只写工作目录，shell 不受限（提示词约束）；只读授权的 runtime 只接收这样的 Session（它在那里没有自己的目录，从账号 home 或第一个授权根起按路径读文件，列不了目录，跑不了命令）；Jarvis `plan_simple`、`explore` 使用 |

因此，上述配置的实际效果是无原生 tools，整个 bash 组作为 actions 提供，包含 task 工具。**这是当前实现与 CLI 优先目标之间的差距，不能据此继续把所有新能力展开成 action。**

当前独立 xllm 默认关闭工具；只启用工具但不指定原生列表时，默认使用 bash 组。function_call 模式拒绝非空 actions 和 `tools2actions = true`；behavior 模式可以同时使用两类入口。不要从 Jarvis 的基础配置推断所有 xllm 调用都默认开放工具。

普通名称只查宿主注册表，所以直接写 `"shell"` 或 `"read_file"` 不能替代 `"group:bash"`，除非宿主另行注册。MCP 来源需要通过底层 `.llm_context` 的 `{mcp: "服务地址"}` 配置，这两个 whitelist 字符串列表没有直接 MCP 写法。

配置映射见 [BehaviorConfig](../../src/frame/lib_opendan/src/protocol/behavior.rs)，展开和校验见 [xllm](../../src/frame/agent_tool/src/xllm.rs)。完整配置见 [Agent State Protocol §7](<../opendan/protocol/Agent State Protocol.md>) 和 [本地 llm_context 配置协议](../llm_context/local_llm_context_protocol.md)。

## 6. 实现差距与迁移顺序

### 6.1 已具备的基础

- `agent_tool` CLI 已覆盖文件读写、搜索、对象访问、todo、memory、notebook 相关能力；另有模型调用和媒体分析子命令。
- `agent-session` 已提供子 Session 创建、等待、输入投递，以及 `ctl subscribe/unsubscribe` 等控制命令。事件订阅不能再仅因涉及 Session 状态就被视为必须保留独立 action。
- shell 已有结构化结果转发；CLI 发起的子 Session 等待与向用户提问（`ask_user`）都已是 task 路径。

### 6.2 尚需收敛的地方

1. ~~在 xllm/runtime 层补齐 runtime task CLI 桥，复用现有 resolver~~（已完成：`agent_tool::task_bridge` + `agent-session task`）；上层再提供 Session 控制桥。
2. 为动态能力提供 CLI 接入和发现路径。当前 `agent_tool` CLI 仍有静态命令表；独立可执行命令可通过执行环境提供，不能把新增能力仅注册到模型 tool 列表。
3. 将动态目录移出公共模型接口：当前 `call_behavior` 的 description 会拼入可调用 behavior 列表；`bash_tools` 手册会写入 system prompt。这两处即使不增加 tool 名，也会改变模型输入前缀。UI Session 已改为宿主关掉 xllm 的 `capabilities` / `cmd_manual` / `runtime_protocol` 段（`XllmDeps.host_prompt_sections`），命令手册改由随 Session 冻结的 cmd_skills（`## Commands`，见 §2.4）承担：冻结后同一 Session 内前缀不变，换 Session 才变；Work 也按创建时选定的 cmd_skills 装配（UI 的运行时调整见 `notepads/opendan-cmd-skill-todo.md`）。
4. CLI 功能与控制语义等价后，再统一调整固定 tool/action 集合、提示词和恢复协议；不在每次能力扩展时改变它们。

媒体分析目前已有 CLI，结果是侧模型生成的文本。若将来要求当前主模型直接接收图片等原生媒体，应扩展稳定的结果协议和宿主处理；当前标准 tool 与 shell 的模型结果通道都是文本，不能把此缺口当作必须新增业务 tool 的理由。

### 6.3 设计验收标准

- 新增一个 CLI / Skill / MCP 能力，不改变既定 tool schema、description、顺序、XML action 用法和公共 system prompt 前缀；动态信息通过运行中的查询结果获得。
- 不依赖 OpenDAN Session，独立 xllm 就能通过 CLI 启动长任务、查询、等待和取消；未知 task、超时、打断和不可取消任务的行为明确。
- 接到上层宿主后，等待和控制命令保留身份、提交顺序、幂等与恢复语义；不把独立子 Session 当作 fork 的替代。
- 文档和提示词只声明实际存在的命令；设计中的 CLI 示例明确标注，迁移前保留可用的任务跟进路径。

## 7. 代码与文档入口

| 内容 | 入口 |
|---|---|
| xllm 工具来源、提示词与结果装配 | [xllm.rs](../../src/frame/agent_tool/src/xllm.rs) |
| runtime task 工具与 resolver | [task_model.rs](../../src/frame/agent_tool/src/task_model.rs)（task 模型、等待预算、“仍在运行”结果）、[tasks.rs](../../src/frame/agent_tool/src/tasks.rs) |
| shell 执行与 CLI 结果转发 | [llm_bash.rs](../../src/frame/agent_tool/src/llm_bash.rs) |
| Agent CLI 命令与分发 | [agent_tool_cli_dev](../../src/frame/agent_tool_cli_dev/src/lib.rs) |
| Session CLI | [xagent.rs](../../src/frame/lib_opendan/src/bin/xagent.rs) |
| skills（work / plan / goal）的列表、安装、禁用、草稿、修订 | [skills.rs](../../src/frame/lib_opendan/src/skills.rs)、[behaviors.rs](../../src/frame/lib_opendan/src/state/behaviors.rs)（冻结） |
| Jarvis 内置 skills | [cmd_skills/](../../src/apps/jarvis_agent/agent/cmd_skills/)、[plan_skills/](../../src/apps/jarvis_agent/agent/plan_skills/) |
| 访问 BuckyOS 的 Agent 工具（TS + websdk） | [buckyos-agent](../../src/tools/buckyos-agent/readme.md)、websdk `cli/modules/` |
| 当前报告与子 context 控制 | [reports.rs](../../src/frame/lib_opendan/src/runner/reports.rs)、[tools.rs](../../src/frame/lib_opendan/src/runner/tools.rs) |

- [OpenDAN AgentTool 开发指南](<../llm_context/agent_tool/OpenDAN AgentTool 开发指南.md>)：接口、CLI、执行环境和结果契约。
- [xllm Rust SDK](../llm_context/xllm_rust_sdk.md)：独立 xllm、runtime 和等待行为。
- [Agent Actions](<../llm_context/Agent Actions.md>)：Action 保持小集合的设计背景；其中历史固定动作表和旧实现路径不能作为当前能力清单。
- [OpenDAN 协议目录](../opendan/protocol/README.md)：Session、Agent State、持久格式与恢复约定。
