# opendan — Agent Loader

`opendan` 以某个 Agent 的 runtime app 身份启动，托管这个 Agent 的 Session，并把 Agent State 作为服务提供出去。Agent 内核（推理循环、Context 调度、Turn、输入总线、Runtime、Agent State 文件协议）在 `llm_context` / `agent_tool` / [`libopendan`](../lib_opendan/README.md) 里；这里没有提示词、没有 behavior 名字的特判、不解析 LLM 输出、不直接改写 Session 状态。一个进程托管一个 Agent。

## 模块

| 文件 | 内容 |
|---|---|
| `main.rs` | 参数、zone 形态与 `--dev` 形态的环境装配（等待绑定的 AgentSpec，读 settings）、退出信号 |
| `loader.rs` | 启动顺序：AgentRoot 身份 → AgentRoot 从部署的包同步→ 角色补充 → `agent.toml` → Agent State（文件实现，进程内登记）→ HTTP → Supervisor → 模块 → 写 `info`；退出时结束托管并等待 |
| `config.rs` | `agent.toml` 里 Loader 的部分：`[loader]`、`[[loader.ui]]`、`[loader.self_check]`、`[loader.goals]`、`[loader.browser]`、`[llm_context]`；配置错误在启动时报出并退出（含 `[session.goal]` 的预算格式与 `[session.goal.self_improve]`） |
| `rootfs.rs` | AgentRoot 目录布局、身份（`.meta/identity.json`，不一致时归档）、从 Agent 包同步（保留本地修改，删除模板去掉的文件，`agent.toml` 按键合并）、恢复内置 skill、同步预览、角色补充文件 |
| `records.rs` | AgentRoot 之外的 Agent 记录：system-config 的 `settings` / `profile` / `info`；`--dev` 用内存或本地目录 |
| `ui.rs` | UI Session + Message Tunnel：inbox 发现、绑定、入站桥（只放行 Owner，群聊规则与群上下文）、出站 sink |
| `tasks.rs` | TaskMgr 接入：`TurnTasks`（每个 Turn 一个 `opendan.agent_turn/v1` task，Agent 自建自跑，root task grant 给 owner）、`CancelBridge`（TaskMgr 的 cancel → Session `stop`） |
| `service.rs` | Agent State kRPC 服务、Session 观测、三个操作、Loader 状态 |
| `home.rs` | 首页用的数据：Agent 资料卡、按模型的 token 用量、UI Session 对应的会话、Agent State 登记的 Workspace 展示 |
| `objects.rs` | 产物出站：报告与回复的文件存进 named store 并绑进本 Agent 的 `artifacts` 桶，`obj://bucket/...` 引用复制进该桶（见下文“产物”） |
| `browser/` | Agent 的常驻浏览器（见下文“浏览器”）：`process.rs` 进程的启动、停止和回收，`cdp.rs` DevTools 协议客户端，`groups.rs` 分组、标签页、租约和操作方，`sessions.rs` 会话到组的换算与写给会话的记录，`rpc.rs` kRPC `browser.*`，`http.rs` 屏幕和上传的入口，`screen.rs` 一条屏幕连接（握手、状态、截屏流的节奏），`input.rs` 用户的输入换成 DevTools 的输入命令，`requests.rs` 页面之外的界面（下拉框、弹框、文件选择、下载、权限、焦点）和注入的脚本 `screen_page.js`、`screen_permissions.js`，`transfer.rs` 上传和下载，`sign_ins.rs` 登录过的网站和认登录的脚本 `sign_in_page.js`，`storage.rs` 浏览器数据和下载占的空间，`background.rs` 后台任务（`browser.background_run`），`hint.rs` 页面提示和它在页面里数数的脚本 `hint_page.js`，`visits.rs` 浏览记录，`mod.rs` 模块本体 |
| `web/` | WebUI：首页（资料卡、工作概况、Session 列表，按手机屏幕设计）+ 观测页（Sessions / Agent State / Loader，`#/sessions` 起），数据全部来自 kRPC |

## Agent 与它的 Owner

zone 内每个 Agent 是一个由模板构造的独立 App（AppId = AgentId，实例 `<agent_id>@<owner>`），由 control_panel 创建。Loader 启动后在 `users/<owner>/agents/*/spec` 里找绑定到本实例的 AgentSpec；还没有时一直等待（每 5 秒查一次，不退出），多于一个时报错退出。AgentRoot 在 `data/home/<owner>/agents/<agent_id>/`。

Add Agent 默认授予当前用户的读写权限，用户可选只读；对应 `agent.create.permission_mode` / `AgentSpec.permission_mode` 的 `read_write`（默认）与 `read_only`。Docker 内 Owner home 按该模式挂载，AgentRoot 在两种模式下始终读写。Session、记忆和技能写入 AgentRoot，不要求用户 home 可写。该授权由创建流程保存，模板更新沿用；不在 `agent.toml` 中设置。宿主调试进程遵循宿主文件权限，不具备 Docker 的只读挂载隔离。

OpenDAN kRPC 对只读 Agent 的 App token 同样检查该授权：保留已有 Owner 校验下的读取，AgentRoot / Session / 技能写操作仅允许操作自己的 AppInstance；禁止 `agent.profile_set`、修改其他 Agent 与未知方法。用户本人登录 Agent WebUI 的 User token 继续按 Owner 权限处理。

| 记录（`users/<owner>/agents/<agent_id>/…`） | Loader 的用法 |
|---|---|
| `spec` | `agent_doc.owner` 是 Owner DID；`agent_doc_object_id` / `generation` 用于 AgentRoot 身份与 `info` |
| `settings` | 启动时读；`role_supplement`、`runtimes` 运行中约 15 秒跟随一次；`allow_group`、`group_chat` 在收到群消息时重新读 |
| `profile` | 首页资料卡读写它（`agent.profile` / `agent.profile_set`） |
| `info` | 加载成功后写入 `{agent_doc_object_id, generation, loaded_at, template_version}`（`loaded_at` 为秒），写不进去时退避重试；control_panel 据此判断就绪 |

- **AgentRoot 身份**：`.meta/identity.json` = `{schema: "opendan.root_identity/1", agent_did, agent_doc_object_id}`（`libopendan::agent_root`）。记录的是另一个 Agent，或同名删除后重建的 Agent（AgentDocument 不同），旧目录整体移到 `agents/.archived/<agent_id>-<毫秒时间戳>`（重名时追加 `-1`、`-2` 等序号），再从空目录初始化，不继承任何数据。没有身份文件的目录（手工准备的）直接认领；身份文件读不懂（损坏、缺 `schema`）时 Loader 报错停下，不归档。
- **模板同步**：每次启动从部署的包（`agent` 子包，有 `agent_skills` 子包时连同它）同步 AgentRoot（`rootfs::sync`）：新文件复制；Agent 没改过的文件跟随模板；模板去掉的文件在没改过时删除，只删 `.meta/rootfs_sync.json` 里记为来自模板包（`origin`: `agent` / `agent_skills`）的文件，删空的目录一起删；`agent.toml` 按键三方合并（Agent 改过的键保留，其余跟随模板，上次的模板原文在 `.meta/rootfs_base/agent.toml`；任何一方不是 TOML 时按整文件处理）；装上的 skill 包拥有的目录不动。“钉住模板”（`template_auto_update = false`）由 control_panel 负责：不再用新模板重建这个 Agent 的 App，除非主人手动 `agent.template.update`；所以 Loader 不看这个开关，`info.template_version` 总是本次部署的包版本（环境变量 `app_instance_config` 里 `agent` 包的 `#<version>`）。删除替换过模板 skill 的 skill 包后，`rootfs::restore_builtin_skill` 当场从部署的包恢复模板的那份。
- **给 control_panel 和 `pikg doctor` 的两个命令**：`opendan check-package <agent 包目录>`（Loader 启动时对 `agent.toml` 的检查、每个 `[session.<class>]`、每个 `behaviors/*.toml`，输出 `{ok, problems[{file, message}]}`，不通过退出码 1）；`opendan rootfs-plan --agent-root <dir> --package <dir> [--skills-package <dir>]`（同步会做什么，`{added, updated, kept, removed, unchanged}`，不改任何文件）。
- **角色补充**：`settings.role_supplement` 写到 `.meta/role_supplement.md`（为空则删除），运行中改了也跟着重写，libopendan 的 behavior catalog 把它接在 `role.md` 之后，并计入 catalog revision。Session 创建时冻结身份文本，修改只对新 Session 生效。
- **只放行 Owner**：消息的发送者是 `record.ingress.extra.principal_did`（msg-center 解析出的本人，例如 Telegram 账号背后的 Owner），没有时是 `record.from`。不是 Owner 的记录只标记已读：不建 Session、不调用 LLM、不回复。聊天命令和撤回也只有 Owner 的生效。
- **聊天命令**（给没有界面的渠道用，Session 看不到它们）：`/stop`、`/cancel` 停止正在处理的这条消息（对当前 UI Session 投 `stop(scope=turn)`；对话和上下文留着，这条消息已经发起的 Work 不受影响；没有在处理的消息时回一句提示）。`/clean`、`/new` 归档当前 UI Session，下一条消息新建一代（Desktop 在用户自己建的聊天里自己处理 `/new`：新建聊天并设为默认，不发给 Agent）（同 `ui.rotate`；这个对话发起的 Work 还没结束时拒绝并列出它们）。`/resume` 恢复这个对话里被宿主重启中断的 Session：UI Session 自己被中断时恢复它（它名下一起中断的 Work 随之恢复），否则恢复它名下最靠上的那些。命令的回复文案在 Agent 包 `i18n/<lang>.toml` 的 `[commands]`，没有时用内置英文。
- **撤回**：Owner 对一条消息发 redact（MessageHub 的“撤回 / 删除”）时，桥把它转成对当前 UI Session 的 `control(retract)`：还没被处理的输入直接丢弃；正在处理的，停止这个 Turn 并在历史里记下撤回；已经回复的不变。已经执行的步骤不会撤销。
- **重启后的中断**：宿主重启前正在处理消息的 UI Session 重启后停在“异常中断”。这时到达的普通消息照常入队，并回一句提示（发 `/resume` 继续或 `/stop` 放弃），同一次中断只提示一次。
- **群聊**：`allow_group = false` 时群消息只标记已读。`allow_group = true` 时由 `group_chat.triggers` 的条件决定哪条群消息触发，任一条满足就开一轮，在任何推理之前判断：每条写“谁”（`owner`、`everyone`、成员 DID 列表）和“怎样”（`mention`：`mentions.dids` 含 Agent DID；`reply`：`thread.reply_to` 是 Agent 的消息），不写列表时只有 Owner 的 @，不认识的条件按不满足处理并记日志。判断是接口 `libopendan::group_trigger::GroupTrigger`（输入是这条消息、最近的背景、预算，输出 `{run, reason}`，同 Goal 检查脚本），内置条件是它的一个实现；哪条条件放行记在 worklog（`control_applied{group_trigger}`）。非 Owner 触发的消息带 `triggered_by="member"`，其中的斜杠命令不当命令。触发时先把同一 mailbox 最近 `group_chat.context_messages`（默认 20，上限 200）条已读消息（不含 Agent 自己的）作为上下文（`delivery.context = true`，保留各自的发言者）按时间顺序投进 Session 队列，再投触发消息。上下文消息不单独组成输入批次、不构成请求，渲染时带 `context="true"`；Session 已经看过的按 ObjId 去重。Agent 包需要 `[[loader.ui]] on = "msg.group"` 规则。

Goals（`[loader.goals] enabled`，缺省开启，没有 Goal 时没有开销）：Supervisor 带 `libopendan::host::goals::GoalHost`。每次巡检按 Goal 列表补建当前 epoch 的 Goal Session（`<agent_root>/sessions/`，`[llm_context]` 为基础配置，class `goal`）、投递 epoch 开始事件（`created` 需 `schedule.start_on_create`）、按本地计划（`every_secs`，`LocalScheduleBackend`）在准入（Goal active、距上次 Activation 不少于 `min_interval_secs`、周期上限未到）后投递定时运行机会，并处理 epoch 迁移（reopen / restart：旧 Session 由其状态闸门结束、Goal State 存档、新 Session 建立）与结束（archive / achieved）。Goal 本身与 Goal Session 的语义见 [Agent State Protocol](../../../design/opendan/protocol/Agent%20State%20Protocol.md) §9。巡检时它也按时间表运行各 Goal 的作业（不推理的程序，Agent State Protocol §9.9）。`[session.goal.self_improve] enabled = true` 时 GoalHost 另播种内置 Goal `self_improve`（整理 Memory、结晶手册、做工具，Agent State Protocol §9.7；`loader.status.modules` 里的 `self_improve`）。一次 Activation 是 Goal Session 的一个 Turn，因此也是一个 TaskMgr task；TaskMgr 取消它（`CancelBridge` 投递 `stop{scope: turn}`）只结束这次 Activation。

托管循环在 `libopendan::host::Supervisor`：登记表里 `driver = 本进程身份` 且未结束（或有待处理 decide）的 Session 各有一个协程循环 `drive(Idle)`；启动后的第一次扫描就是恢复；空闲超过 `idle_unload_secs` 且没有待推进工作的 Session 被卸载，有新输入时再装载。

Turn 与 task：zone 形态下每个 Turn 打开时在 TaskMgr 建 task（幂等键 `agent_turn:<agent_did>:<sid>:<turn>`，input = `{agent_did, session_id, session_kind, turn, inputs}`），子 Session 的 Turn 挂在创建它的那个 Turn 的 task 下；Session 是 task 状态的唯一写入方（Running + message、Waiting(ChildTask / Dependency / External)、Succeeded `{summary}`、Failed、Stopped → Canceled）。`--dev` 没有 TaskMgr，不建 task。

占位：Agent 包 `i18n/<语言>.toml` 的 `[outbound]` 有 `accepted` 文案、msg-center `msg.get_edit_capability` 回答可编辑、且 Turn 打开超过 `[loader] placeholder_delay_ms`（默认 3000）或已有首次工具调用时，先发占位（带 `agent_task`），Turn 结束时以一条 edit 替换；`stopped` / `finished` 是停止与无正文结束时收尾占位的文案。其余情况只发最终回复（同样带 `agent_task`）。

提问：Session 里的 `agent-session ask-user` 让 Turn 等用户回答时，占位立即发出（不等 `placeholder_delay_ms`），问题以 `relates_to {thread → 占位}` + 顶层 `agent_ask {anchor, call_id, turn, input}` 出站；群聊里问题 `mentions` 主人（MessageHub 只对被提到的成员进入回答态）。用户的下一条消息就是答案（MessageHub 的回答带 `thread → 占位`，选项回答带 `machine {intent: "agent_ask.answer", data {call_id, option}}`）；Turn 结束时占位被 edit 成结果。TaskMgr 的 Turn task 在等待期间为 Waiting（reason `input`，“waiting for the user's answer”）。

产物：报告的 `artifacts`、结构化回复的 `artifacts` 与回复正文的 `<attachment path=…>` 经 `objects.rs` 交出。工作目录里的文件以交付名存进 named store（`StoreInNamedMgr`，不链接本地文件），绑进模板声明的 `user/<agent_id>/<owner>/artifacts`（`data` / `documents`：归用户、卸载 Agent 不删、默认 versioning），key `<对象 id 前 16 位>/<名字>`，create-only（已存在且是同一对象即同一产物）；给出的是 `obj://bucket/...`（如 AICC 结果 `user/aicc/<owner>/outputs/...`）时 `bucket.copy` 进 `artifacts`，不再上传字节；`cyfile:` 等对象 id 原样转交。绑定成功才算交付：失败是 `report` 工具的错误（Agent 可改正重试）、结构化回复的 `artifacts not delivered`，或回复正文里该附件的拒绝说明。交付后 `ReportArtifact.url` 与回复 ref 的 `uri_hint` 都是这个 `obj://bucket/...`，`state/reports/<id>/` 里的稳定副本删除。中间文件用模板的 `scratch` 桶（`temp`，7 天，app 池 `storage_quota_mib` 只约束它）。入站附件保持 ObjId；AgentRoot、Session 工作目录、`runs/`、`usage.jsonl` 仍在文件系统（Agent 自己的电脑）。`--dev` 没有对象存储，产物只留稳定副本，在回复里按名字写出。

Runtime：启动时在 Agent State 幂等补建内建 Runtime `container`（本进程所在环境，`roots` 为 AgentRoot 的 `workspaces/` 与 owner 的 home）与 `host`（宿主机，执行器落地前不可用），首页在 Workspace 旁列出。

通知：Loader 有通知服务时（zone：msg-center `notify.*` 的 `ZoneNotify`，以 Agent 的 owner 为收件人；`--dev`：AgentRoot 下的文件实现，用 `xagent notify answer` 扮演用户），没有队列的 Work 的 `ask-user` 作为 `input` 通知发出、有界等待（缺省 3 小时，`[session.work] ask_user_timeout_secs`），Turn task 的等待原因为 `HumanInput`（code `ask_user`，`related_task_id` 为通知的任务）；Goal 的 `questions` 发成通知，回答以 `answer` Activation 回流。msg-center 把 Agent 通知的副本另投到会话后，在 Agent 自己 INBOX 该会话写的 `buckyos.notify.delivered` 记录被 msg bridge 转成该会话 UI Session 的 `_notify` 观察（没有 Session 时新建一代，回复坐标取自记录；UI Session 只在有消息时开口）。监视器按通知任务的 kevent（30 s 列表兜底）在回答后立即重新装载提问的 Session、让 Goal 立即收取回答。Agent State 服务透传 `notify.*`（见 Agent State Protocol §8）。

## 运行

```bash
# zone 内（node-daemon 在容器里启动，或 ./debug_jarvis.sh 在宿主机上启动）；appid = AgentId
opendan --app-id <appid> [--agent-bin <Agent 包目录>] [--service-port <n>] [--web <目录>] [--trust-loopback]

# 开发形态：不需要 zone，文件队列，没有 msg-center
opendan --dev --agent-root <dir> --agent-did <did> --queue-dir <dir> \
        [--owner-did <did>] [--records <dir>] [--who app:opendan@local] [--agent-bin <Agent 包目录>] \
        [--port <n>] [--web <目录>] [--poll-ms <n>]
```

`--dev` 没有 system-config：`--records <dir>` 下的 `settings.json` / `profile.json` / `info.json` 充当 Agent 记录（缺省全部取默认值、只在内存里；手写的 `settings.json` 要带 `"schema_version": 1`）；没有 AgentSpec，`identity.json` 只记 `agent_did`，不写 `info`。

`--trust-loopback` 只用于本机调试：来自回环地址、不带 token 的调用按 owner 处理（本机网关转发来的请求也是回环地址，所以不要在正式环境里用）。服务端口被占用时进程直接退出：占着端口的就是同一个 Agent 的另一个宿主。

端口：`--service-port`（= `--port`）→ `$BUCKYOS_SERVICE_PORT` / `$OPENDAN_SERVICE_PORT`（调度器分配）→ 4060。`xagent` 可执行文件与 `web/` 目录取自 `opendan` 所在目录。

多入口：`opendan` 按调用名分派——`xagent` / `agent-session` → xagent CLI；`llm_understand_media`；buckyos-agent 的 AICC 命令（`aicc-tool`、`gen_image` …）与 `buckyos` → 在 `$BUCKYOS_ROOT/libexec/buckyos-tool/runtime/deno` 上运行 `libexec/buckyos-agent` / 调 `bin/buckyos[.cmd]`，在 Session 上下文里补上 Agent 的 BuckyOS 身份（`session.service_token`）；`agent_tool` 的工具名 → agent_tool CLI。`opendan install-agent-tools [<dir>]` 把标准环境的命令（清单 `libopendan::baseline::STANDARD_TOOLS`）布置成本程序的入口（缺省 `$BUCKYOS_ROOT/bin/agent-tools`；Unix 符号链接，Windows 硬链接或复制，不经脚本转参）；node-daemon 启动时调用它，并把该目录放在节点执行器每条命令 PATH 的最前面（primary-runtime TODO §2.2）。

开发形态下用 xagent 创建由 OpenDAN 驱动的 Session：

```bash
export OPENDAN_AGENT_ROOT=<dir> OPENDAN_AGENT_DID=<did> LIBOPENDAN_QUEUE_DIR=<dir> LIBOPENDAN_WHO=app:opendan@local
xagent new --objective "…" --llm-context "$LC" --msg "…" --no-run     # 创建者 = 驱动者 = app:opendan@local
OPENDAN_AGENT_ROOT= xagent list --state-url http://127.0.0.1:4060/kapi/opendan   # 经 kRPC
```

## 调试流程

日常调试不用容器，功能调对之后再用本地镜像确认发布后的效果。两步都要求 DV 环境已经在跑（`uv run start.py`）。

**1. 宿主机上调试（快）**

```bash
cd src && ./debug_jarvis.sh            # 可选：[owner] --agent <agent_id> | --no-build | --installed | --port <n> | -- <opendan 参数>
```

- 先要有一个用 Jarvis 模板创建的 Agent（桌面 Add Agent，或 `test/test_opendan/agent_target.ts --create <名字>`）。不指定 `--agent`（或 `$AGENT_ID`）时取 owner 名下第一个 ready 的 Agent，没有则取第一个已绑定的；列表来自 `rootfs/bin/service_debug.tsx agents <owner>`。
- `cargo build`（debug）后以该 Agent 的构造 App 身份（AppId = AgentId）在前台运行，Agent 包直接读 `src/apps/jarvis_agent/agent`，WebUI 读 `frame/opendan/web/dist`（没有则用已安装的）。改了包里的提示词或 Rust 代码，Ctrl+C 再跑一次即可；已有 Session 冻结的 behavior 不变，发 `/clean` 开新一代 Session 才会用上新的（对话的历史被压缩之后也会重新冻结）。重启后正在工作的 Session 停在“异常中断”，要手工恢复（首页的“全部恢复”、`/resume`、`xagent ctl <sid> resume`）。
- 脚本先停掉 node-daemon 拉起的 `buckyos-app-*` 容器，再占住 app 的服务端口，容器因此起不来（node-daemon 日志里会持续有 `docker run` 失败，属于预期）。容器抢先回来时 opendan 拒绝启动，脚本再停一次容器并重试。Ctrl+C 退出后 node-daemon 会自己把容器拉回来。
- 容器不在时 zone 网关没有到 app 的路由，WebUI 直接开 `http://127.0.0.1:<服务端口>/`，本机访问不需要登录（`--trust-loopback`）。
- 消息收发、AICC、kmsg、kevent 都是真实服务：`test/test_opendan/test_agent_loader.ts` 可以直接用（`OPENDAN_URL=http://127.0.0.1:<服务端口>/kapi/opendan`）。

**2. 本地测试镜像（发布前确认）**

```bash
./build_aios --local-test              # 只构建本机架构，镜像 local/aios-test，不推送
cd src && uv run start.py --skip-update
```

`--local-test` 构建完会把 `$BUCKYOS_ROOT/etc/devenv.json` 的 `aios` 指向这个镜像，node-daemon 重启后就用它创建 app 容器，和镜像发布后的效果一样（入口脚本、包同步、容器内路径、经网关的 SSO 都走真实路径）。删掉 `devenv.json` 里的 `aios` 就回到发布镜像；`start.py --all` 全新安装会清掉它，需要重新执行一次 `--local-test`。

## kRPC 接口

WebUI 通过同源 `/api/opendan` 访问托管本页面的 Agent，由 zone 网关按应用域名转发；本地调试也使用这条路径。`/kapi/opendan` 用于直连 Loader，同一服务也挂载在 `/kapi/<agent_id>`（AgentSpec 的完整 AgentId，包含域名中的点），供 Desktop 经 zone 网关的 `service_info[agent_id]` 同源访问。所有路径使用相同的 owner/root 鉴权；客户端通过 `agent.list` 的 DID → AgentId 映射定位，不把会话 token 发送到消息提供的任意 URL。zone 网关把 `/kapi/<name>` 解释为服务名，不能用 `/kapi/opendan` 访问没有同名系统服务的 Agent 应用。

`GET /api/opendan` 不需要 RPC token，返回 `{"app_id": "<托管本页面的 app>" | null}`：WebUI 用它向 zone 换取 session token（token 是签给这个 app 的）；`--dev` 形态返回 `null`。经 zone 网关访问仍需本应用的 SSO cookie。

经 zone 网关访问时，网关只放行带 zone 登录（本主机的 SSO cookie）的请求，其余一律 302 到 zone 登录页；脚本发起的调用跟不过去（跨源），表现为 `Failed to fetch`。续期失败（例如 verify-hub 重启后不再认得 refresh token）时 zone 会清掉 cookie，登录就此失效。WebUI 在调用出现传输错误时用 `GET`（`redirect: manual`）探一次：被网关重定向即显示“登录已失效”，“重新登录”重新加载页面，由网关带到登录页。

以上路径均使用标准 kRPC（`POST`，`{"method","params","sys":[seq, session_token]}`）。调用方身份 `who` 来自 session token（verify-hub 签发）：Agent 的 owner（经任何 app）与 zone root 可访问；`--dev` 形态不校验。错误的 `error` 字段里带 JSON 文本 `{"kind","message",…}`（kRPC 会加前缀 `Failed due to reason: `，从第一个 `{` 起解析）（`kind` 取值同 `OpenDanError::to_json`，如 `not_found`、`invalid_argument`、`input_full`、`queue_missing`）。

### 终端诊断的内部入口

Zone 模式下，`terminal.diagnostic` 只接受空参数对象和 control-panel 发给当前应用的单次票据。OpenDAN 使用自己的 App 身份向 control-panel 领取并校验操作，直接通过已有的 Agent Daemon 执行流提交一次命令或查询结果。外部调用方无法在此方法中指定设备、命令或操作标识。开发模式与 `--trust-loopback` 都不能绕过票据校验。详见 [终端命令诊断协议](../../../design/arch/agent_daemon.md#desktop-终端的命令诊断)。

### Agent State（与 `AgentStateClient` 一一对应）

实现在 `libopendan::state::krpc`，客户端是 `KrpcAgentStateClient`（`state::connect` 的 `Krpc` 分支，`$OPENDAN_AGENT_STATE_URL`）。只提供读与带署名的写；驱动者在 lease 下的写入（`report_state`、`perception.append`、`commit_cursor`、`register_version`）与 Agent 级锁依赖 flock，不上 kRPC。

| method | params | result |
|---|---|---|
| `agent.info` | – | `{agent_did, agent_id}` |
| `sessions.reserve_id` | `{kind, key, parent_dir?: string}` | 预留或复用短 Session ID（`<kind前缀>-YYYYMMDD-N`） |
| `sessions.lookup` | `{sid}` | `RegistryEntry \| null` |
| `sessions.query` | `{query?: RegistryQuery}` | `RegistryEntry[]` |
| `sessions.children_of` | `{parents: string[]}` | `RegistryEntry[]` |
| `sessions.register` | `{entry: RegistryEntry}`（`created_by` 必须是调用方） | `RegistryEntry` |
| `sessions.post_input` | `{sid, input: PostedInput}`（`from` 由服务端改写为调用方） | `index: number` |
| `sessions.verify` | – | `string[]`（标记为 unreachable 的 sid） |
| `activity.active` | `{me?: sid, limit?}` | `ActiveSession[]` |
| `perception.last_seq` | `{sid}` | `number` |
| `cognition.query` | `{session: sid, query: MemoryQuery}`：以该 Session 的身份（宿主按其配置绑定的授权主体）主动查询 Memory，`include_recent_perceptions` 打开时待整理感知另列 | `QueryResult` |
| `cognition.read` | `{session: sid, reference}`：`item_x[@N]` 返回认知与来源，`<sid>:<seq>` 返回感知；看不到的一律 `not_found` | `MemoryRead` |
| `cognition.notebook_append` | `{note: NotebookNote}` | `null` |
| `artifacts.list` / `artifacts.head {aid}` / `artifacts.versions {aid}` / `artifacts.version {aid, ver}` | | `ArtifactHead[]` / `ArtifactHead \| null` / `ArtifactVersion[]` / `ArtifactVersion \| null` |
| `artifacts.decide` | `{aid, ver, decision: accept \| discard}`（服务端在调用期间持有 `artifact:<aid>` 锁） | `DecideResult` |
| `behaviors.identity` / `behaviors.list` / `behaviors.get {name}` / `behaviors.revision` | | `IdentityText` / `BehaviorMeta[]` / `BehaviorConfig \| null` / `string` |
| `runtimes.list` / `runtimes.lookup {runtime_id}` | | `RuntimeRecord[]` / `RuntimeRecord \| null` |
| `runtimes.register {request}` / `runtimes.update {runtime_id, request}` / `runtimes.check {runtime_id}` / `runtimes.unregister {runtime_id, expected_revision}` | 写，署名为调用方；内建 Runtime 不能取消登记；`check` 只重新探测可达性、平台、桌面并写回记录，不查命令 | `RuntimeRecord` / `null` |
| `runtimes.check_commands {runtime_id, commands, full?}` | 诊断（`xagent runtime check <id> --commands a,b [--full]`）：此刻在这台 Runtime 上找这些命令，`full` 再跑出版本；结果只在返回值里，不写记录、不进提示词 | `ToolsCheck` |

类型定义：`libopendan::protocol`（`agent_state.rs`、`state.rs`、`config.rs`、`input.rs`、`worklog.rs`、`behavior.rs`）与 `libopendan::state::{activity, perception, cognition, artifacts}`；JSON Schema 在 `test/opendan/schema/`。

### Session 观测（只读）

`session.read {sid, report?: bool = true, worklog?: number = 40}` →

```jsonc
{
  "entry": RegistryEntry,
  "state": SessionState,          // 含 open_turn、waiting_for、process_stack、pending_events、outbox、reply、live_run
  "report": "…",                  // report.md
  "worklog": [WorklogEntry],      // 尾部，新→旧（按 seq 排序）
  "note": "…",                    // 目录不可读等说明；此时没有 state
  "config": { "session": {…}, "runtime": {…}, "workspace": …, "subscriptions": […], "channels": {…},
              "behavior": "…" | null, "frozen": { "catalog_rev", "frozen_at_ms", "frozen_by", "behaviors": ["…"] } },
  "binding": Binding | null,      // runtime 绑定
  "statistics": SessionStatic | null,
  "runs": ["<run_id>", …],
  "lease_holder": LockInfo | null,
  "children": ["<sid>", …],
  "hosted": HostedStatus | null
}
```

没有任何对 Session 目录的写接口。

`session.worklog {sid, turn?: number, before?: number, after?: number, limit?: number = 50}` 读取已提交的执行记录：给 `turn` 时只读这个 turn，不给时按提交顺序读整个 session（MessageHub 点 work session 卡看到的连续日志）：

```jsonc
{
  "agent_did": "…", "session_id": "…", "turn": 1,
  "entries": [WorklogEntry],
  "next_before": 1234, "next_after": 5678, "committed": 5678,
  "complete": false, "task_id": "…",
  "children": [{"created_by_call": "<run_id>/<call_id>", "session_id": "…", "name": "…"}]
}
```

`entries` 按 seq 从旧到新排列：给了 `turn` 时仅含这个 turn；不给时含全部记录，没有 turn 的记录（`created`、控制、拒收等）也在内，`turn_started` / `turn_ended` 就是 Turn 之间的分隔，响应里 `turn`、`task_id` 为 null。首次读最近一页；`before` 反向翻页，`after` 从上一响应的 `next_after` 向前补读。游标是 worklog 的字节边界，不允许同时传入或越过 `state.worklog.committed_bytes`；`limit` 范围 1–200。单次最多检查 2000 条记录，因此空页仍可能有 `next_before`，实时补读的 `next_after` 也可能小于 `committed`，客户端需继续读取。`next_before = null` 表示该 turn（不给 turn 时为整个 session）的更早记录已读尽。翻页期间日志继续追加不会改变既有游标。

给了 `turn` 时 `complete` 根据 `turn_seq / open_turn` 判断，包括失败、停止等终态；不使用只统计成功轮次的 `turns_completed`。不给 `turn` 时 `complete` = session 已 Finished 且这一页读到了已提交的末尾（`next_after == committed`）。`task_id` 来自仍保留的 `turn_tasks` 绑定，历史绑定被清理时可为 null，日志仍可读。`children` 来自 session 登记表的 `origin.created_by_call`，按 run/call 精确挂在创建调用上；子 session 的首个 turn 是其 work task 的入口。此接口沿用整个 OpenDAN 的 owner/root 读权限，单有 TaskMgr grant 不授予 worklog 权限。

`session.work_cards {sid, task_id}` 返回一个 UI Turn 建出的 work session 卡片（MessageHub 回复气泡下的附属 UI，`notepads/done/messagehub-worksession-ui-todo.md` §3）：

```jsonc
{
  "agent_did": "…", "session_id": "<ui sid>", "task_id": "<ui turn task>",
  "complete": false,              // Turn 已关闭，且每张卡（含 Todo 卡）都已终态
  "sessions": [{
    "session_id": "…", "shape": "simple | plan | explore",
    "title": "…",                 // ≤60 chars：create-worksession --title；没有时取 objective 首个非空行
    "created_at_ms": 0, "finished_at_ms": null,
    "state": "queued | running | needs_input | paused | succeeded | failed | blocked | stopped",
    "turns": 0,                   // 开过的 Turn 数；0 = 从没开始（还在排队，或没开始就被停止）
    "line": "…",                  // ≤160 chars，见下
    "usage": { "input_tokens": 0, "output_tokens": 0, "rounds": 0,
               "models": [{ "model": "gpt-6.1-sol@cliproxy", "input_tokens": 0, "output_tokens": 0 }] },
    "model": "gpt-6.1-sol@cliproxy" | null,   // 最近一个成功 Round 的实际模型
    "subtree_usage": null,        // plan：自身 + 全部子 session（Todo）的 usage 之和
    "todos": null                 // plan：{rev, total（不含 cancelled）, done, items: [{todo_id, seq, title, status, mode,
                                  //   attempt（最新一次，0 = 还没有）, blocked_by, block_reason, card: <该 attempt 的 work session 卡> | null}]}
  }]
}
```

- 筛选：`sessions.children_of([sid])` 中 `origin.parent_task == task_id` 的 session，按 `created_at_ms` 排序；plan 再读 `children_of([plan])` 与 `todos.json`，Todo 卡不再嵌 `todos`。
- `state` 自上而下取第一条：Finished 按 outcome（无 outcome 视为 stopped；outcome 为 failed、而 `last_error` 是它自己 `blocked` 的报告（`kind: reported_failure`、`outcome: blocked`）时为 `blocked`，即缺用户才能给的东西，如权限、决定）→ `paused` → 等输入（`needs_input`）→ 还没开过 Turn 的 Created / Ready（`queued`）→ 其余 `running`（包括在等自己的任务、子 session 或 timer）。
- `line`：succeeded / stopped 取结局的首个非空行（`state.result.answer`，其次提交的 report，最后是 report.md 去掉 `# Report — …` 与 `- session:` 等头部之后的正文）；failed / blocked 取 `last_error.message`，没有再取结局；paused 取暂停原因（因排队暂停的除外）；running 时 Turn 开着取 `one_line_status`（实时：调用带 `intent` 时就是 intent），Turn 之间取最后一个已关闭 Turn 绑定的 `summary`（该 Turn 的回复）。needs_input、queued、因排队暂停的（`paused: queue`）以及没有原因的 paused / stopped 为空串，由 UI 用本地化文案。
- `usage` 每次调用全量读该 session 的 `usage.jsonl`，不读 `static.json`（多 Turn Work 运行中为 0）；xllm 接手的 run 的推理只记在 run.json，这部分不计入。
- 鉴权同 `session.read`（只读白名单 `is_read`，owner/root 读权限）；被拒或 Agent 不认识这个方法时 Desktop 退回原来的任务区。

### 操作（都只是向 Session 的输入总线投一条记录）

| method | params | 说明 |
|---|---|---|
| `session.stop` | `{sid, reason?, scope?: session \| turn}` | `control(stop)`。`turn`：针对消息的 stop，只关当前 Turn，没有打开的 Turn 时报错。`session`（缺省）：针对 Session 的 stop，按会话类型——Work / self_check 以 stopped 结束（连同未结束的子 Session），Goal Session 让它的 Goal 休眠，UI Session 报错（对话不能停，清空上下文用 `ui.rotate`） |
| `session.pause` / `session.resume` | `{sid, reason?}` | `control(pause)` / `control(resume)`。暂停级联到未结束的子 Session；resume 也是恢复“异常中断”的入口，级联到同一次中断的子 Session |
| `session.decide` | `{sid, decision: accept \| discard, note?}` | `control(decide)` |
| `session.route_group` | `{sid, route_group: string \| null}` | `control(route_group)`：Session 用的 AICC 路由策略组（属于调用者；`null` 清除），子 Session 没有自己的就用最近祖先的，下一次推理起生效。`session.read` 返回 `config.route_group`（自己的）与 `route_group`（生效的 `{group_id, session_id}`），`ui.conversation` 的 `current` 带 `route_group`、`route_fallbacks` |
| `session.post` | `{sid, text}` | 以调用方身份投一条文本消息。只收控制命令的 Session（纯 Work，`session.input_policy = none`）拒绝并说明 |
| `ui.rotate` | `{sid}` | clean：归档这个 UI Session（投 `stop(scope=archive)`，旧会话以 stopped 结束、原样保留），同一对话的下一条消息新建一代。它名下还有未结束的 Work 时报错（`unfinished_works: …`）。返回 `{archived, finished}`；`finished: false` 表示等了 20 秒旧会话还在收尾 |
| `sessions.delete` | `{sid}` | 门面方法。删除一个已结束的 Work / self_check 会话，连同它全部已结束的后代（目录和登记项；感知流不动）；有未结束的后代、或是 UI / Goal 会话时报错。返回 `{deleted: [sid…]}` |

返回 `{index}`（`session.post` 另带 `key`）。投递后服务端让 Supervisor 装载该 Session。每个 Session 都有输入队列，控制命令一律走它；收不收消息是另一回事（Session Control Protocol §8）。

另有两个只读方法给会话侧面板用：

| method | 参数 | 返回 |
|---|---|---|
| `ui.conversation` | `{peer_did, session_id?}` | `{current, generations}`。`generations` 是这个对话历代的 UI Session（`{session_id, created_at_ms, finished_at_ms?, outcome?}`，按创建时间）；`current` 是未结束的最新一代，没有时为 `null`：`{session_id, route_key, run_state, paused, needs_input, one_line_status, open_turn?: {turn, task_id}, unfinished_works, prompt: {frozen_at_ms, current, changed[]}}`。`paused` 是暂停来源（`user \| parent \| interrupted \| goal \| budget \| queue`）或 `null`。`prompt.changed` 列出与“现在新建一个同类会话会冻结到的内容”不同的项（`role.md`、`self.md`、`i18n`、`behaviors/<name>`、`cmd_skills/<name>`），算上了 owner 改过的 UI 集合和被禁用的手册。匹配规则：会话的回复去向是 `peer_did`，且 `to_session` 等于 `session_id`（`dm:` 开头的会话 id 也匹配没有绑定聊天会话的） |
| `session.work_tree` | `{sid, unfinished_only?}` | `{agent_did, session_id, complete, sessions}`：这个 Session 名下的 Work 组成的树。节点是 `session.work_cards` 的卡片，多一个 `children`（不是 Todo 的子 Work）；plan 的 Todo 绑定的卡片同样往下展开，到第 4 层为止。暂停着的卡片带 `paused`（来源）。一次只做一件的对话（浏览器会话）里排着队的 Work 是 `paused: queue`，规则见 Session Control Protocol §7.1。`unfinished_only` 时去掉整棵都已结束的分支（进行中的 plan 保留完整的 Todo 列表）；`complete` 为真表示名下没有未结束的工作 |

### 嵌入会话的逐条执行状态

Desktop 系统页从 `msg.get_app_request` 确认所属应用和受理结果后，用回执里的消息 ID 调用目标 Agent 的 `ui.message_status {peer_did, session_id, msg_id}`。三个参数依次是主人的 DID、MessageHub 的具名私聊会话 ID 和消息 ObjId。Zone 只接受 Agent 主人登录 Desktop 的非受限 `control-panel` 用户令牌。第三方应用只能通过嵌入协议按自己的请求号查询。

该方法只读。它逐代核对会话的收件箱与回复去向，在进行中的回合里查消息键，或在已提交的工作日志里查 `TurnStarted`、`InputBatch` 和同一回合的 `TurnEnded`。同一回合先后消费的多条消息共享执行状态。返回值仅含 `status` 和失败时的 `reason`。

| `status` | 含义 |
|---|---|
| `pending` | 没有找到已消费的记录。保留消息中心的受理结果，查询不会投递消息、创建会话或启动推理。 |
| `running` | 回合在进行中，包括等待工具或子任务。 |
| `waiting_user` | 回合需要用户输入，或因用户暂停、重启中断而需要手动恢复。对于 `ask_user`，只认当前回合正在等待且尚未关闭的提问。 |
| `completed` | 回合已完成。业务结果由应用另行确认。 |
| `failed` | `reason` 为 `input_rejected`、`turn_failed`、`budget_exhausted` 或 `stopped`。 |

### Session 进程（session token）

节点 session-runtime 上的 `agent-session` 等 helper 看不到 AgentRoot、也收不到 `OPENDAN_*` 环境：它在 Session 工作目录找到 `.opendan/session.json` 与 `.opendan/session.token`（每次绑定由 libopendan 写入，24 小时），以该 token 调用本服务（节点上经 `http://127.0.0.1:3180/kapi/<agent_id>`）。session token 不走 verify-hub，只能调用下面四个方法，`sid` 若给出须与 token 一致，拒绝为 `forbidden`：

| 方法 | 参数 | 作用 |
| --- | --- | --- |
| `session.helper` | `{request: {argv, stdin?, call_id?}}` | 在本服务所在机器以该 Session 的环境（`OPENDAN_*`、AgentRoot、PATH 层）运行一条 `agent-session` 命令（`xagent` 程序），返回 `{exit_code, stdout, stderr}`；`call_id` 进 `XLLM_CALL_ID`（建子 Session 的幂等键） |
| `session.task` | `{request: {op: state \| wait \| cancel, task_id, wait_ms?}}` | 本进程正在推进的该 Session 的 run 的 task resolver（等同本机的 `XLLM_TASK_ENDPOINT`）；没有进行中的 run 时 `unknown` |
| `session.token_refresh` | `{}` | 新 token 与到期时间 |
| `session.service_token` | `{}` | Agent 自己的 BuckyOS 会话 token、app id、owner：节点上的 `buckyos` / AICC 命令以 Agent 身份调用服务 |

密钥在 `<agent_root>/state/session_token.key`；任何能看到 AgentRoot 的驱动者都能签发，服务端校验。实现：`libopendan::session_context`。

### Goals

Agent State 门面的 `goals.*`（读：`goals.list / get / revision / changes / state / epoch_state / activations / schedule / check_script / stats / jobs / job_runs / job_log / settings`；写：`goals.create / revise / set_status / reopen / restart / set_check / job_put / job_run / job_set_enabled / job_rollback / job_delete / settings_set`（`settings_set` 只 owner：所有 Goal 的单次 Activation 预算），参数与权限见 Agent State Protocol §9.5–§9.6，`session` 参数是调用方自报的所在 Session）。写成功后服务端让 Supervisor 立即 reconcile 该 Goal（建 Session、迁移 epoch）。驱动者 / 宿主写（`goals.write_state`、`goals.append_activations`、`goals.prepare_epoch`、`goals.end_epoch`、`goals.write_schedule`）一律拒绝。宿主另提供：

| method | params | 说明 |
|---|---|---|
| `goals.activate` | `{goal_id, reason?, request_id?}` | 手动运行机会（不经准入），事件 key `goal:<goal_id>:activate:<request_id>`；返回 `{index, key}` |
| `goals.post` | `{goal_id, text, session?}` | 交给 Goal 的一条消息（Agent 自己发给自己，`delivery.from_name = "feedback from <session:… 或调用方>"`），成为一次 Activation 的输入；返回 `{index, key}` |
| `goals.delete` | `{goal_id}` | 删除已结束的 Goal（Agent State Protocol §9.6），在宿主的 reconcile 锁内做；返回 `{goal_id, sessions}`。只有 owner 能调，Agent 只能归档 |

Goal 不存在 → `not_found`；Goal 已结束（achieved / archived）→ `goal_conflict`。

### Skills

Agent 的 skills：work / ui skill（`cmd_skills/<name>/SKILL.md` + 可选 `references/`）、plan skill（`plan_skills/<name>/SKILL.md`）、goal skill（`goal_skills/<name>/SKILL.md`）。服务挂在 `/kapi/opendan` 与 `/kapi/<agent_id>`（经 NodeGateway 可达）。**只有 owner 能装、删、禁用和改 UI 集合**，skill 包（`.pikg`）还要求 owner 是 Zone 管理员（本服务读 `users/<user>/settings` 判断，root 算管理员）：入口是系统安装对话框（WebUI Skills 页拉起它）、本服务的 WebUI Skills 页（草稿）与 `buckyos skill … --agent <agent_id>`；任何 Agent 的 App 身份（含本 Agent 自己，不论权限模式）调下表的 owner 方法都被拒。Agent 在 Session 里只有 `agent-session skill list | status | revise`。Session 冻结手册时：被禁用的不取、点名时拒绝；`scope: ui` 的只进对话；声明了 `platforms`、而 session-runtime 的系统不在其中的不注入，提示词里也不列出，点名时拒绝（理由只讲平台）；除平台外不拿 runtime 匹配手册，命令在不在用的时候才知道；plan（行为声明 `[capabilities] cmd_skills = "candidates"`）不冻结手册，只在首个输入里看到 `<skill_candidates>`。状态记在 `.meta/skills_state.json`（`disabled` / `ui_cmd_skills` / `usage` / `install` / `audit`），安装记录在 `.meta/skills.json`。实现在 `libopendan::skills`、`src/home.rs` 与 `src/skill_packages.rs`。

| method | params | 说明 |
|---|---|---|
| `skills.list` | `{kind?: work \| plan \| goal}` | `SkillMeta[]`：`kind`、`name`、`scope`、front matter 的 `description` / `requires` / `commands` / `platforms`（旧手册的 `baseline` 读到即忽略）、`origin`（`package` / `installed` / `imported` / `local`）、`install`、`size`、`references`、`enabled`、`disabled`、`usage`、`install_state` |
| `skills.state` / `skills.ui_get` | `{}` | 状态文件全文；UI 集合 `{names, source: state \| template, total_bytes, available}` |
| `skills.status` | `{}` | 每个 work / ui skill 一条：`name`、`scope`、`enabled`、`off`（停用的原因）、`requires`、`platforms`、`commands`（逐命令 `{command, package?, installed}`：来自哪个扩展包、Zone 里装没装，没有扩展包提供时无 `package`；标准层的命令不列）。不探测任何机器；扩展包取自 control-panel 的 `ext_tools.status`（期望状态里启用的，或某个节点上 `active` 的，算装了），读不到时只列命令 |
| `skills.install_plan` | `{pikg: {content_obj_id, pikg_digest} \| draft \| package, source?}` | 不落盘：`identity`（skill 包是 AppId，其余是包名）、`skills`（含 `replaces`）、`removes`（同一个包旧版本有、新版本没有的 skill）、`risk {level, findings[{code, level, where, note}]}`（手册正文的发现）、`plan_digest`、`command_sources`（每篇 work 手册的 `commands` 各来自哪个扩展包、装没装，同 `skills.status`，不核对任何 runtime）；skill 包另有 `pikg {app_id, app_doc_object_id, pikg_digest, trust, source}`（`trust` 即 `pikg_trust::assess_reader` 的安全等级、内容类别、风险等级）、`landing {kind: agent_skills, installed, version_decision, version_rejection}`；`blockers`（`same_version_different_content`、`downgrade`、`invalid_version`）非空就装不了。调用者不是 Zone 管理员时，带 `pikg` 的计划和安装都以 `forbidden`（消息以 `admin_required:` 开头）拒绝，不读包 |
| `skills.install`（owner；skill 包还要是 Zone 管理员） | `{pikg \| draft \| package, plan_digest, replace?, source?}` | `plan_digest` 不符拒绝（它覆盖包的身份、版本、内容、对象 ID、文件摘要，以及要覆盖和删除的 skill）。`pikg` 是经 Control Panel 放进 Zone 的 `.pikg`（`apps.staging.finalize` 的 `content_obj_id`），本服务用自己的身份经 `/ndm/proxy/v1` 读出（≤ 64 MiB），用 `PikgReader` 校验，按 AppId 走版本规则（同版本不同内容、降级拒绝；升级删掉新版本没有的 skill），记录 `install.pikg`（`PikgInstallRecord`）。`package` 只给目录和目录来源，客户端整包发来（受 1 MiB 请求体限制），不带 PIKG 的身份。skill 是纯文本：文件只能是 `<cmd_skills\|plan_skills\|goal_skills>/<n>/SKILL.md` 与其 `references/…`，都是 UTF-8 文本；带 `tools/` 的包被拒绝（命令做成扩展包）。另一个包（另一个 AppId）的同名 skill 要 `replace`。安装就是校验加复制，装完即启用。草稿装完即删，来源记为 `imported` |
| `skills.remove`（owner） | `{kind, name}` 或 `{app_id}` | 只删已安装的（模板自带的用禁用）；`app_id` 删一个包带来的全部 skill（目录、草稿来源按包名）。被删的 skill 当初替换过模板自带的，由 Loader 的 rootfs 当场放回（`restored`） |
| `skills.set_enabled` / `skills.ui_set`（owner） | `{kind, name, enabled, reason?}` / `{names \| null}` | 禁用任何来源的 skill；设置新对话的手册集合（`scope` 含 `ui`、已启用，`null` 回到模板缺省） |
| `skills.self_improve_set`（owner） | `{duty: memory \| manuals \| tools, enabled}` | 开关内置 Goal `self_improve` 的一项职责（`.meta/skills_state.json` 的 `self_improve`，没有记录为开） |
| `skills.import`（owner） | `{text, name?, scope?, source?, runtime_id?}` | 文本写入 `skills_drafts/.inbox/<id>/source.md`，起一个 `skill_import` Work 产出草稿；不安装。返回 `{session_id, inbox}` |
| `skills.drafts` / `skills.draft_file` / `skills.draft_discard`（owner 才能丢弃） | `{}` / `{slug, file}` / `{slug}` | `skills_drafts/<slug>/` 下等 owner 确认的草稿 |
| `skills.note_frozen` / `skills.revise` | Agent State 门面 | 冻结时宿主累计使用记录；Agent 改写自己的手册（`local` / `imported`）正文，旧文留在 `revisions/` |

新建 Session 读取当时已安装的手册，运行中的 Session 保持冻结正文。模板 PIKG 若带 `agent_skills` 子包，node-daemon 以 `BUCKYOS_AGENT_SKILLS_PKG_DIR` 只读挂入，Loader 启动时与 `agent` 子包一样同步进 AgentRoot（模板 pinned 时不同步）。

### 同步任务

AI Workspace 数据源背后的程序（`kind: zone` 来源的 `source.sync = {agent_id, task_id}`）：本 Agent 的宿主按任务自己的时间表用 Deno 运行，只能连声明的主机，产出写到 AgentRoot 的 `sync/<task_id>/out.json`（`aiws.sync.v1`）。文件、运行、时间表与失败见 Agent State Protocol §11，实现在 `libopendan::sync`。Agent 在 Session 里用 `agent-session sync list|get|put|try|run|enable|disable|delete`（手册 `aiworkspace_sync`）。

谁能调：owner 与 owner 的 Agent（只读 Agent 也能管自己的任务）可调全部，除 `sync.set_secret`；AI Workspace 服务自己的会话（`aiworkspace` 系统服务的 System / Device 主体）只能调 `sync.run`、`sync.get`；`sync.set_secret` 只有 owner 本人的人的会话（`principal_kind: user`，不是 root，不是任何 App 或 Agent）。

| method | params | 说明 |
|---|---|---|
| `sync.list` / `sync.get` | `{}` / `{task_id}` | `{tasks: [Task]}` / `Task`：`{task_id, title, version, hosts, schedule: {every_secs}, inputs, secrets: [{name, set}], enabled, state: ok \| failing \| disabled, output: {path}, last_run?, failures}` |
| `sync.put` | `{task_id, title, program, hosts, schedule: {every_secs ≥ 900}, inputs?, secrets?: [名字]}` | 新建（启用）或修改；程序变了 `version` 加一并重新计失败数；没给的 `inputs` / `secrets` 保留原值；去掉的凭据名连值一起删 |
| `sync.set_enabled` / `sync.delete` | `{task_id, enabled}` / `{task_id}` | 停用的任务不按时间表跑，`sync.run` 报错；运行中的任务删除报 `busy` |
| `sync.set_secret`（owner 本人） | `{task_id, name, value: string \| null}` | 只能填任务声明的名字；返回 `Task`（不含值） |
| `sync.try` | `{task_id, program?, hosts?, inputs?, secrets?}` | 运行一次（不重试），什么都不写：`{run, preview: {status, records, sample（前 3 条）, error?, kind?, fields?, business_time?, truncated?, log}}`；没 `put` 过的任务要给 `program` |
| `sync.run` | `{task_id, wait_ms? ≤ 120000}` | 立即运行（有进行中的就加入它），等到结束或 `wait_ms`：`{run}`（`status` 可能仍是 `running`） |
| `sync.runs` | `{task_id, limit?}` | `{runs: [Run]}`，新的在前 |

### 首页

| method | params | result |
|---|---|---|
| `agent.profile` | – | `{agent_did, agent_id, display_name, avatar, bio, owner_did, desktop_url, zone_agent_id, read_only}` |
| `agent.profile_set` | `{display_name?, avatar?, bio?}` | 同 `agent.profile` |
| `agent.msg_tunnel` | – | 消息通道（目前只有 Telegram）：`{agent_id, platform: "telegram", bot_account_id, state: none \| pending \| bound \| failed \| skipped, owner_identity, read_only}`，不含 bot token |
| `agent.msg_tunnel_set`（只有 owner） | `{platform: "telegram", bot_token}` | 绑定或更换 bot，返回新的 `agent.msg_tunnel` |
| `agent.msg_tunnel_remove`（只有 owner） | `{platform: "telegram"}` | 解除绑定，返回新的 `agent.msg_tunnel` |
| `usage.models` | – | `{now_ms, since_ms, models: [{model, hour, day, all}]}`，`hour` / `day` / `all` 为 `{input, output, total}` |
| `ui.bindings` | – | `[{session_id, to, to_session, kind}]` |
| `runtimes.settings` | – | 这个 Agent 被分配的 runtime：`{runtimes: {<id>: {enabled, target}}, default_runtime_id, configured_default_runtime_id}`。`default_runtime_id` 是当前生效的 owner 默认（配置的那台被停用时落到私有），`configured_default_runtime_id` 是 owner 配置的值 |
| `runtimes.settings_set` | `{runtime_id, enabled?, default?}` | 启用 / 停用一台已分配的 runtime、设 owner 默认。runtime 允许什么（目录、操作、ComputerUse、期限）是 runtime 自己的配置，不在这里改；分配由 control panel 做（`agent.update`）。私有 runtime 及其别名不能停用；停用默认 runtime 不清默认。上面有正在运行的 Session（见 `runtimes.impact` 的 `running_sessions`）时停用被拒绝（`sessions_in_progress: …`，列出这些 Session），没有绕过的参数：先停止它们或等它们结束。等着在它上面跑的 Todo 不拦，派发时进 `block_reason`。启用设备 runtime 经 control panel 的 `agent.runtime_enable`（同一台设备同时只有一个 Agent 启用）。返回新的 `runtimes.settings` |
| `runtimes.remove` | `{runtime_id}` | 从这个 Agent 移除一台已分配的 runtime：记录转 `retired` 留作历史，runtime 本身还在 owner 的目录里，可以再分配。拒绝私有 runtime 及其别名；上面有进行中的 Session 时同样拒绝（`sessions_in_progress`），Workspace 与等待的 Todo 不拦。返回新的 `runtimes.settings` |
| `runtimes.impact` | `{runtime_id}` | 停用或移除会碰到什么：`{runtime_id, owner_default, blocking, running_sessions[sid], active_sessions[{session_id, kind, class, title, run_state}], pending_todos[{session_id, todo_id, title, status}], workspaces[{workspace_id, name, directory, lifecycle}], usage}`。`active_sessions` 是绑在它上面、没结束的全部 Session；`running_sessions` 是其中已经开始运行、且这台 runtime 当前可用的那些（停用会中断它们）；`blocking` = `running_sessions` 不空，这时停用和移除被拒绝 |
| `home.workspaces` | – | Agent State 中全部已知 Workspace 的展示字段，包含归档和不可访问记录，不输出私有备注与策略引用 |
| `home.summary` | – | 首页概况和 MessageHub 面板共用的数字：`{sessions: {working, waiting, failed, interrupted, total}, memory: {perceptions, pending, cognitions, last_consolidation_at_ms}, goals: {active}, skills: {work, plan, goal, disabled}, runtimes: {enabled, unavailable}}` |
| `memory.overview` | – | `{cognitions: {current}, perceptions: {total, pending}, last_consolidation_at_ms, maintenance_goal_id, recent: {cognitions: MemoryEntry[], perceptions: MemoryEntry[]}}`；`recent` 是最近添加的 5 条认知和 3 条感知 |
| `memory.list` | `{layer: cognition \| perception, limit?, cursor?}` | `{entries: MemoryEntry[], next_cursor?}`，按添加时间倒序；`limit` 缺省 20、至多 100 |
| `memory.read` | `{reference}` | 同 `cognition.read` 的 `MemoryRead`，不要 Session：认知（`item_x` / `item_x@N`）带来源视图，感知（`<sid>:<seq>`）带原记录 |
| `memory.forget` | `{reference, expected_revision?, reason?}` | owner 删除一条：`{reference, layer, state, occasion_id, cleanup_pending?}`。只有 owner 能调 |
| `deliveries.recent` | `{limit?, before?, route_key?}` | 交付索引（[Agent State Protocol](../../../design/opendan/protocol/Agent%20State%20Protocol.md) §6.1）：`{entries: [{at_ms, name, obj_id, url?, mime?, size?, session_id, ui_session_id?, route_key?, source: report \| reply}], next_before?}`，新的在前；`limit` 缺省 20、至多 200；给 `route_key` 时只返回这个对话的 |

- 资料：读写系统配置里的 Agent `profile`（与 control_panel 的 `agent.profile.*` 是同一份）；没有昵称时 `display_name` 是 Agent 用户名（AgentId 的第一段）。`agent.profile_set` 只改传入的字段，传空字符串清除该字段。`display_name` ≤ 64 字符，`bio` ≤ 500 字符，`avatar` 是图片 data URL，≤ 128 KiB。`owner_did` 是 AgentSpec 里的 Owner DID（`--dev` 取 `--owner-did`），`desktop_url`（zone 桌面的地址，MessageHub 在其 `/messagehub`）在 `--dev` 形态下为 `null`。`zone_agent_id` 是 control_panel 里的 Agent 标识（`--dev` 为 `null`）；`read_only` 表示这是只读 Agent 的 runtime，它不能写资料，WebUI 这时用主人自己的会话调 control_panel 的 `agent.profile.set`。
- 消息通道：Agent 的 Telegram bot 由 control panel 保管，服务用 Agent 自己的会话转调 control panel：读是 `agent.get`（`bot_account_id` 取 `settings.msg_tunnels`，`state` 取 `install.tunnel_state`，`agent_id` 是 control panel 的 AgentId），写是 `agent.set_msg_tunnel` / `agent.remove_msg_tunnel`（先向 Telegram 校验 token）。`owner_identity`：owner 的 `users/<owner>/profile` 系统联系人里有没有 Telegram 账号，没有时 control panel 拒绝绑定（`owner_identity_missing`）。失败是 `kind: other`，`message` 里带 control panel 的原因码（`owner_identity_missing`、`telegram_bot_invalid`、`telegram_unreachable`、`invalid_bot_token`、`tunnel_not_found`）。bot token 只进不出：读接口、错误和日志都不带。绑定 / 解除和 `sync.set_secret` 一样是 owner 的，任何 Agent（包括它自己）都不能调。只读 Agent（`read_only: true`）自己的会话被 control panel 拒绝写操作，WebUI 这时用 owner 本人的会话直接调 control panel 的 `agent.set_msg_tunnel` / `agent.remove_msg_tunnel`（带 `agent_id`）。
- 用量：汇总登记表里各 Session 的 `usage.jsonl`（[Session Directory Protocol](../../../design/opendan/protocol/Session%20Directory%20Protocol.md) §4），按 `all.total` 降序；`hour` / `day` 是最近 1 小时 / 24 小时。`model` 是 AICC 路由最终选中的模型，取不到时是请求里的模型别名。没有 `usage.jsonl` 的旧 Session 不计入，`since_ms` 是最早一条记录的时间。
- `ui.bindings`：UI Session 的回复去向（`session_config.json` 的 `channels.outbound`）。WebUI 据此把 Session 链接到 MessageHub：对方是 owner 时打开 owner 自己与 Agent 的会话（`/messagehub?entityId=<agent>&sessionId=<to_session | dm:<agent>>`），否则以观察模式打开 Agent 的会话（`entityId=<对方>&sessionId=<收件箱会话>&ownerDid=<agent>&mode=observe`，参数顺序与 MessageHub 报告的当前页面相同，已经显示这个会话的窗口只被提到前面）。没有绑定会话的 Session（work、self_check 等）在 WebUI 里进入自己的详情页。链接保留这个地址（中键、新标签页照旧）；普通点击经 App Frame 的 `app.open`（`{app: "messagehub", path: "/?<同样的参数>"}`）交给系统，在桌面或 BuckyOS 客户端里开出或复用 MessageHub 窗口并切到这个会话，系统打不开时在新标签页打开这个地址并提示。
- 首页的 Runtime 卡片直接读 `runtimes.list`：名称、id、可用性、是否内建、建议根目录、不可用原因。
- runtime 停用、被移除、到期或不再应答时，Loader 给还没结束、冻结在它上面的 Session 打上标记（`sessions.query` 条目的 `runtime_unavailable`，值是原因）并通知 owner 一次；Session 不会被迁到别的 runtime，runtime 恢复可用后标记消失。条目的 `runtime_id` 是 Session 冻结到的 runtime，`sessions.query` 的 `query.runtime_id` 按它过滤。
- `home.summary` 的 Session 计数口径：`working` = `run_state` 是 running / ready，或有打开的 Turn，或 waiting 且不是 `needs_input`（等自己发起的工作、Goal 等下一次机会）；`waiting` = 没结束且不是 working；`failed` = 以 failed 结束；`interrupted` = 因宿主重启停住、等人恢复的（登记表目前不带暂停来源，恒为 0）。Memory 的几项与 `memory.overview` 同源；`skills` 的三个数只算启用的，`disabled` 是停用总数；`runtimes.enabled` 是没退役且启用的，`unavailable` 是其中当前不可用的。
- `memory.*` 是 owner 的视图，不按 Session 的授权过滤，每条带 `subjects`（它属于谁的范围）。`MemoryEntry = {layer, reference, summary, kind, state, at_ms, revised_at_ms?, revision?, subjects, session_id?, deletable, absorbed_into?, cleared?}`：认知的 `reference` 是 `item_x@N`，`state` 是 `active | disputed`，`at_ms` 是首个修订写入的时间，修订过的另带 `revised_at_ms`；感知的 `state` 是 `pending`（没处置过）/ `deferred` / `absorbed` / `duplicate` / `discarded`，`absorbed_into` 是承接它的认知引用（数组），正文已清理的带 `cleared: true`、`summary` 为空。计数口径：`cognitions.current` = 状态 active 或 disputed 且不是 salience（列表也只列这些）；`perceptions.total` = 正文没清理的；`perceptions.pending` = 其中还没有终态处置的（`pending` 与 `deferred`）。`last_consolidation_at_ms` 取内置整理 Goal（`maintenance_goal_id`）state 里的 `last_successful_consolidation_at_ms`，没有这个 Goal 时两项为 `null`。游标是排序位置（上一页最后一条），翻页期间写入的新条目不会让它失效。扫描结果按 Memory 的版本缓存，没有新的提交、感知或清理就不重读文件。
- `memory.forget`：认知写一个 `deleted` 的新修订（历史修订保留，不能复活），`expected_revision`（或引用里的 `@N`）不是当前修订、或它已经删除时拒绝；没有终态处置的感知处置为 `discarded` 并清掉正文，已吸收 / 重复 / 已丢弃的拒绝，错误里带承接它的认知引用。服务在调用期间持有 `memory_consolidation` 租约：整理 Goal 正在运行时返回 `busy`，什么都不改。冲突的错误是 `kind: other`、`message` 以 `memory_conflict:` 开头。这是一次单独的提交（`produced_by.goal_run = owner:<调用者>`），不写整理 Goal 的 state，“最近整理时间”不动。读过被删认知的 Session 下一批收到 `hint withdrawn (deleted), do not rely on it (<引用>)`，不带原陈述。
- `home.workspaces` 从 Workspace Manager 查询已知目录，不按 Session 是否使用过或本机目录是否存在过滤。首页展示稳定 ID、Runtime、目录、使用属性、生命周期、最近可用性检查、错误与冲突，按稳定 ID 关联 Session 和产物。检查访问调用 `workspaces.check`；重新定位调用 `workspaces.discover` 并同时提交目标 ID 和预期登记修订，失败保留原登记。重新定位只供新的 Session 使用，既有 Session 的绑定保持不变。

### 浏览器

Agent 的常驻浏览器：一个无头 Chromium，跑在 Agent Service 所在的私有 runtime 里，按需启动，登录状态整个 Agent 共用；标签页按会话分组，一组同一时刻只有一方（用户或 Agent）在操作。接口契约（结构、错误码、屏幕、上传）在 [Agent Browser Protocol](../../../design/opendan/protocol/Agent%20Browser%20Protocol.md)，这里只列方法。

| method | params | 说明 | 谁能调 |
|---|---|---|---|
| `browser.status` | `{group_id?, session_id?}` | Status：是否启用、可用、在运行，不可用的原因（`unavailable_code`：`disabled`、`no_package`、`not_downloaded`，加一句说明 `unavailable`；`not_downloaded` 时另有 `download {package, item, state, downloaded_bytes, size_bytes, error}`），版本，浏览器会话（`default_session_id`），唯一的标签组 `default` 的操作方、Agent 状态和标签页。不启动浏览器 | owner、Agent |
| `browser.ensure` | `{request_ms?}` | 没在运行就启动；返回 Status。浏览器还没下载到这个节点（`not_downloaded`）时，第一次调用经 control-panel 的 `ext_tools.download` 请求节点下载，立刻返回带 `download {package, item, state: downloading, downloaded_bytes, size_bytes, request_ms}` 的 Status，不在这次调用里等；调用方带着拿到的 `request_ms` 再调，直到没有 `download` 就接着启动。这个请求的答复是失败时报 `browser_unavailable`（`not_downloaded`，消息是失败原因，连续失败时带下次重试的时间）。一次使用只请求一次 | owner、Agent |
| `browser.acquire` | `{session_id}` | 取得会话所在组的租约（默认 60 秒；没在运行就启动）：`{lease_id, group_id, ttl_ms, expires_at_ms, cdp_url, tabs, active_tab_id}`。用户接手着时 `user_in_control` | Agent |
| `browser.renew` / `browser.release` | `{lease_id}` / `{lease_id, state?: done \| stuck, note?}` | 续租 `{expires_at_ms}`；释放 `{}` | Agent |
| `browser.request_handover` | `{session_id, reason: password \| captcha \| other, note?}` | 请用户接手：租约作废，浏览器由用户持有；`{group_id}`（总是 `default`） | Agent |
| `browser.take_over` / `browser.hand_back` / `browser.hand_to_agent` | `{group_id}`（只认 `default`） | 接手、交还、交给 Agent；返回 Group，并给浏览器会话写一条 `_browser` 记录 | owner |
| `browser.bind_default` | `{session_id}` | 把这个 MessageHub 会话定为 Agent 的浏览器会话（D35）：`_browser` 记录投给它，它的 UI Session 带 `browser` 手册（D36）；`{default_session_id}`，记在 `groups.json` | owner |
| `browser.clear_profile` | `{}` | 停掉浏览器，清空登录状态和缓存 | owner |
| `browser.upload` | `{request_id, zone_path, done?}` | 回应屏幕上的一个 `file_chooser` 请求：用调用者的令牌从 Zone 读 `zone_path`（nfs-server 的 `stat` 加 `/nfs/v1/read`），存到 `<浏览器目录>/uploads/<request_id>/`；带 `done` 时把这个请求收到的文件一起交给页面的输入框。`{}` | owner |
| `browser.download_export` | `{download_id}` | 把一个下载好的文件登记成命名对象（绑进 `artifacts` 桶，并交给调用者），供 App 存进 Zone：`{obj_id, name, size}` | owner |
| `browser.sign_ins` | `{}` | 登录过的网站：`{sign_ins: [{host, state: pending \| signed_in \| signed_out, account, signed_in_at_ms, checked_at_ms, via: form \| handover \| check}]}`（协议 §7.4）。不需要浏览器 | owner、这个 Agent 自己 |
| `browser.sign_in_report` | `{host, signed_in, account?}` | Agent 核对后报这个网站登录的是谁（`agent-browser signin`）；`{}` | owner、这个 Agent 自己 |
| `browser.sign_out_site` | `{host}` | 退出一个网站：清掉会发给它的 cookie 和它的站点数据，记录标为 `signed_out`；`{cookies}` | owner、这个 Agent 自己 |
| `browser.storage` | `{}` | `{profile_bytes, downloads_bytes, measured_at_ms}`，60 秒内重复调用用上次的结果（协议 §7.5）。不需要浏览器 | owner、这个 Agent 自己 |
| `browser.background_run` | `{script_path, url?, args?, timeout_s?}` | 在浏览器的一个后台标签页里跑一段脚本（`.mjs`，默认导出 `async ({ page, request, save, url, args }) => data`），同步返回 `{data}`；不取租约，同一时刻只跑一个，其余排队（协议 §7.1） | owner、Agent |
| `browser.page_hint` | `{}` | 当前标签页是用来读的还是用来办事的：`{hint: reading \| task \| unknown, url, title}`，不用模型；不启动浏览器（协议 §7.2） | owner、Agent |
| `browser.visits` | `{since_ms?}` | 主人看过的网址：`{enabled, visits: [{url, title, first_at_ms, last_at_ms, dwell_ms, count}]}`，新的在前，至多 500 条（协议 §7.3）。不需要浏览器 | owner、这个 Agent 自己 |
| `browser.visits_set_enabled` / `browser.visits_clear` | `{enabled}` / `{}` | 开关浏览记录 `{enabled}`；清除 `{}`。不需要浏览器 | owner |

- 权限：“owner”的方法在 `is_owner_only` 里，任何 Agent 的 App 身份（含本 Agent 自己）调不通；“Agent”的方法本 Agent 的 App 身份不论对 owner 目录是只读还是读写都调得通。`browser.visits`、`sign_ins`、`sign_in_report`、`sign_out_site`、`storage` 另有一条（`is_own_only`）：主人名下别的 Agent 不论权限都调不通，只有 owner 和这个 Agent 自己。`session.stop` 投递成功后作废被停会话持有的全部租约（协议 §5.2）。
- 错误的 JSON 在 `kind`、`message` 之外带 `code`（`browser_unavailable`、`user_in_control`、`lease_lost`、`no_such_group`、`no_such_tab`、`no_such_request`、`no_such_download`、`too_many_tabs`、`upload_too_large`、`invalid_argument` 等）。`browser_unavailable` 在原因是模块关着、节点没装 ext-core、浏览器还没下载好时另带 `unavailable_code`（取值同 `browser.status`）；屏幕握手的 `error` 和上传的 503 正文也带。
- 浏览器在不在是每次调用现查的（`process.rs` 的 `find_chromium`），不记“不可用”的结论：ext-core 装好、浏览器下载好之后，下一次 `browser.status`、`ensure`、`acquire` 就可用，不用重启 Agent Service。`loader.status` 的 `modules` 里 `browser` 那一项是服务启动时看到的情况，之后不更新，当前状态看 `browser.status`。
- 屏幕：`GET <挂载路径>/browser/screen` 升级成 WebSocket（协议 §3）。连上后 5 秒内的第一条消息是 `hello {token, group_id, viewport}`，按 owner 校验（和 kRPC 同一个 `caller`，方法名 `browser.screen`：Agent 自己的 App 身份连不上），通过后回 `ready`。一条连接看一个组：组的状态一变就收到全量的 `state`；当前标签页的画面是 JPEG 帧（`Page.startScreencast`），最多一帧没确认、只留最新、每秒最多 15 帧；用户的触摸、鼠标、按键、文字和输入法组字换成 DevTools 的输入命令送进页面，操作方是 Agent 时被丢弃（回 `agent_in_control`）。视口跟着连接：手机按手机模拟（尺寸、触屏、手机 UA），可以切桌面版。几条连接看同一个标签页时，标签页用最近设置视口的那一条的；它断开或不再看这个标签页，就换成剩下的连接里最近设置的那个，不重新加载；每条连接的 `state.viewport` 报的是生效的那个。Agent 的 Playwright 截图会让页面上的设备模拟失效，所以操作方从 Agent 回到用户时（租约释放、过期、被接手）给正在看的标签页重套一次视口，不重新加载。浏览器启动时关掉了光标闪烁（`--disable-blink-features=CaretBlinking`），有焦点的输入框不会每半秒出一帧。浏览器没在运行时连上会启动它；浏览器重启后连接自己换到新的标签页。客户端 30 秒不说话就断开。
- 页面之外的界面（协议 §3.4）由屏幕显示：下拉框的选项、JS 弹框（60 秒没人回应就关掉）、文件选择、下载完成、被拒绝的权限请求，还有焦点是否落在可输入的元素上。等回应的请求记在模块里，屏幕重连后重发。为此每个标签页都开着 `Runtime` 域，带一个隔离环境里的脚本（`screen_page.js`，页面自己的脚本看不到）和一个页面环境里的脚本（`screen_permissions.js`，只包了几个会要权限的调用），并拦下文件选择框；会弹权限提示的权限在浏览器启动后一律设成拒绝。
- 本机文件上传：`PUT <挂载路径>/browser/upload/<request_id>?name=<文件名>[&done=1]`，`Authorization: Bearer <令牌>`，请求体边收边写盘，单个文件上限 100 MiB（413 `upload_too_large`），失败时正文是 `{code, message}`（协议 §4）。
- 下载：浏览器的下载落在 `<浏览器目录>/downloads/<download_id>`；模块记着最近 64 个、每个 24 小时，过了连文件一起删，服务重启后不认以前的 `download_id`。
- 进程环境里的 `OPENDAN_BROWSER_RPC`（`http://127.0.0.1:<服务端口>/kapi/<agent_id>`）是会话里的命令（`agent-browser`）找到这组方法的地方；私有 runtime 的会话继承它，其他节点上的会话没有，也就没有常驻浏览器。
- 登录过的网站（`browser/sign_ins.rs`，协议 §7.4）：页面脚本在主人提交带密码框的表单后数可见的密码框（只看空不空，不读内容），连续 3 秒没有就记一条 `pending`；主人接手后交还时也记。记录在 `<AgentRoot>/state/browser/sign_ins.json`，`clear_profile` 清空。
- 后台任务（`browser/background.rs`，协议 §7.1）：`browser.background_run` 由 `agent-browser background-run` 执行，可执行文件是 `OPENDAN_AGENT_BROWSER`，否则是工具目录里的 `agent-browser`（ext-core 提供），找不到时 `browser_unavailable`。这个子进程不继承服务的环境：只留 `PATH`、语言环境和指到临时目录（`<浏览器目录>/job/`，任务结束就删）里的 `HOME`、`TMPDIR`，服务的会话令牌到不了脚本手里。它开的标签页归 `_job` 组（不出现在 `status` 里、不落盘、不计入 `max_tabs`）。同一时刻只跑一个，其余排队；任务进行中算浏览器在用，不会被空闲回收。浏览器只为后台任务启动时不重开存下来的标签页，任务跑完 `background_idle_stop_secs` 后就停；有人来看或 Agent 取了租约就补开标签页、按平常的规则。
- 浏览记录（`browser/visits.rs`，协议 §7.3）：有人在看屏幕、操作方是用户、不在密码交接期间时，`default` 组当前标签页的网址去掉查询串和片段后记进 `<AgentRoot>/state/browser/visits.jsonl`（一行一条，90 天、至多 5000 条）；开关在同目录的 `visits.json`，没有这个文件时取配置的 `visits`。
- 配置 `agent.toml` 的 `[loader.browser]`：`enabled`（默认 `true`）、`idle_stop_secs`（默认 600：没人看、没有租约这么久就停掉，标签页存进 `<AgentRoot>/state/browser/groups.json`，下次启动重开）、`max_tabs`（默认 12）、`visits`（默认 `true`：浏览记录的缺省开关，主人改过之后以改的为准）、`background_idle_stop_secs`（默认 60：只为后台任务启动的浏览器，任务跑完这么久就停）。浏览器的可执行文件是 `OPENDAN_CHROMIUM`（调试和测试用，设了就不看在线项），否则是工具目录里的 `chromium` 启动器（ext-core 提供）。浏览器本体是 ext-core 的在线项，不随包分发，包装好以后由节点下载到 `$BUCKYOS_ROOT/tools/online/chromium/`（容器里 `/opt/buckyos/tools/online/chromium/`），记录在旁边的 `chromium.json`；启动器按自己的位置找它。没有启动器（`no_package`）或记录没到 `ready`（`not_downloaded`：还没下载、正在下载、下载失败）时模块报不可用，其他功能照常；`browser.ensure`（`agent-browser` 每次用浏览器前都先调它）遇到 `not_downloaded` 就请求节点下载并报进度（`browser/download.rs`），下载只由节点的 reconciler 做。目录是 `OPENDAN_BROWSER_DIR`（容器里是 `/opt/buckyos/instance/browser`），否则 `<AgentRoot>/.cache/browser`。

### Loader 状态

`loader.status` →

```jsonc
{
  "agent_did": "…", "agent_id": "…", "who": "app:…@…", "agent_root": "…",
  "started_at_ms": 0, "now_ms": 0,
  "authentication": { "state": "ready | retry_pending | unavailable | reauthorization_required",
                      "last_error": null, "error_code": null, "denial": null,
                      "since": null, "next_retry_time": null } | null,
  "modules": [ { "name": "ui | task_mgr | goals | browser | self_check | self_improve | notify | agent_state_service | webui",
                 "enabled": true, "running": true, "note": "…" } ],
  "hosted":  [ { "session_id", "class", "loaded", "loaded_at_ms", "drives", "last_result": DriveResult,
                 "last_result_at_ms", "idle_unload_secs", "reason" } ],
  "ui": { "scans", "last_scan_ms", "last_error",
          "inboxes": [ { "route_key", "session_id", "delivered", "dropped", "held", "last_at_ms" } ] } | null,
  "goals": { "backend": "local", "goals", "active", "paused", "ticks", "last_tick_ms",
             "last_fire": { "at_ms", "goal_id", "what": "<事件 key>" } | null,
             "skipped": [ { "at_ms", "goal_id", "what": "slot N skipped: paused | min_interval | period_budget" } ],
             "errors": [ { "at_ms", "goal_id", "what" } ] } | null,
  "errors": [ { "at_ms", "source", "message" } ]
}
```

`hosted` 只在内存里，重启后由登记表重建，不是协议。

`authentication` 在独立 `--dev` 模式下为 `null`；Zone 模式直接读取共享 runtime 的认证状态，`since` 和 `next_retry_time` 为 Unix 秒。`retry_pending` 按退避重试；`unavailable` 和 `reauthorization_required` 停止复用失效凭据，需要宿主重新核验授权并重建实例。UI inbox bridge 和默认 AICC 调用先通过同一续期入口，新工具执行环境读取续期后的 token；显式配置的 AICC provider token 只作用于该请求。`hosted.last_result` 与 Session `last_error` 保留绑定失败诊断，临时认证失败允许退避重试，认证终止时保留输入游标和 outbox。进程或模块仍在运行不表示认证健康。宿主恢复流程见 [runtime-login](../../../design/sdk/runtime-login.md)。

zone 内启动时，进程把 `AGENT_TOOL_HOST_ID` 设为 `<device did>/<app instance id>`（已设置则不动）：容器每次重建都会换 hostname，Session 的 runtime 绑定与 lease 用这个稳定身份。

## 测试

容器附件真实链路回归（在 `src/` 下编译，再将测试二进制放入正在运行的 Agent 容器）：

```bash
cargo test -p opendan --test container_artifact_dv --no-run
docker cp <上述命令输出的测试二进制> <agent-container>:/tmp/container_artifact_dv
docker exec -e OPENDAN_DV_AGENT_ROOT=<容器内现有AgentRoot> -e OPENDAN_DV_SESSION_ID=<现有sid> \
  <agent-container> /tmp/container_artifact_dv --ignored --nocapture --test-threads=1
```

测试经 SessionService 获取 Agent 当前 token，使用 Rust runtime 将临时文件存入 NamedStore、经 NodeGateway 绑定到 artifacts 桶，再核对绑定和读回内容，最后删除本次测试的绑定。不会调用 LLM 或推进现有 Session；token 不打印、不落盘。测试二进制须与容器架构及运行库匹配，也可编译为对应 musl target。已有授权 token 文件时，可用 `OPENDAN_DV_SESSION_TOKEN_FILE` 代替上述两个环境变量。

提示词人工 review（在 `src/` 下运行）：

```bash
cargo test -p opendan --test loader jarvis_prompt_review -- --ignored --exact --nocapture --test-threads=1
```

每次运行覆盖 `src/target/prompt-review/jarvis-chat-route.txt`（相对仓库根目录，独立于 `CARGO_TARGET_DIR`）。测试加载当前源码中的 `apps/jarvis_agent/agent`，通过真实 Loader、Session 和提示词组装链路处理私聊“你好 Jarvis”，在 `LlmClient::infer` 入口捕获请求，写出按原顺序排列的完整 messages、工具描述与参数 schema、模型设置。文本保留换行，非文本内容块保留 JSON。LLM 回复与消息服务使用本地模拟，无需在线 Zone 或模型密钥。

这是手动运行的 review 测试，不对提示词内容做断言或快照比较；只有装配、运行或文件写入失败才报错。输出覆盖 `chat_route` 首轮请求，不包含 `plan` / `do` / `goal` 的推理场景。每次创建全新的临时 AgentRoot 和 Session，因此会读取最新模板；输出中的 Session ID、时间和临时路径可能变化。

```bash
cargo test -p opendan -- --test-threads=1

# 浏览器模块对着真的 Chromium（平时的用例用假的浏览器：tests/fake_browser）：启动与停止后无残留进程、被杀后自动重启、
# 空闲回收后恢复标签页和登录状态、租约给出的端点。OPENDAN_TEST_PLAYWRIGHT=<脚本.mjs> 时最后一条另跑 `node <脚本> <cdp_url>`
#（脚本用 Playwright 的 connectOverCDP 连上，开一个标题为 "From Playwright" 的页面再断开）；OPENDAN_TEST_LOG=1 打印模块日志
OPENDAN_CHROMIUM=<chrome 可执行文件> cargo test -p opendan --lib browser::tests::real -- --ignored --test-threads=1

# 屏幕对着真的 Chromium：帧是视口大小的 JPEG、手机视口下页面走手机分支、点按 / 文字 / 组字 / 按键作用到页面、
# 下拉框 / 弹框 / 权限 / 文件选择 / 下载、Agent 持租约时用户输入被丢、浏览器被杀后连接自己恢复、
# 两条连接看同一个标签页时用后设置的视口并在它断开后换回来、有焦点的输入框 5 秒里不出帧（光标常亮；换 Chromium 版本必跑）、
# 另一条调试会话截图（Agent 的 Playwright 就这样截）之后租约结束时页面又是手机的样子。
# OPENDAN_TEST_FRAMES=<目录> 时把几帧存下来（看之前先 magick x.jpg x.png）。
OPENDAN_CHROMIUM=<chrome 可执行文件> cargo test -p opendan --lib browser::screen_tests::real -- --ignored --test-threads=1

# 后台任务对着真的 `agent-browser background-run` 和真的 Chromium（平时的用例用假的 agent-browser）：用户在操作、
# Agent 持租约、浏览器停着三种情况都能跑，互不影响；只为它启动的浏览器不重开标签页、很快停掉。
# 启动器是装好的 ext-core（1.3.6 起）里的 agent-browser；对着源码时写一个脚本：
#   NODE_PATH=<装了 playwright-core 的目录>/node_modules exec node publish/exttool/ext-core/browser/agent-browser.mjs "$@"
OPENDAN_CHROMIUM=<chrome 可执行文件> OPENDAN_AGENT_BROWSER=<启动器> cargo test -p opendan --lib browser::background -- --ignored --test-threads=1

# 真实 zone（DV 环境）：登录、Loader 状态、一次对话往返、经 Loader 观察 Session
# Agent：BUCKYOS_TEST_AGENT_CREATE=<名字>（没有就创建）| BUCKYOS_TEST_AGENT_ID=<agent_id> | 当前用户第一个 ready 的
cd test/test_opendan && deno run --config ../deno.json --allow-net --allow-env \
  --unsafely-ignore-certificate-errors test_agent_loader.ts ["<消息>"]     # OPENDAN_FOLLOW_S=300 继续打印后续消息（work session 的结果）

# 意图分析的问答（P/Q/A/R）：发请求，Agent 提问时退出码 10 并打印问题，再按 MessageHub 的方式回答
cd test/test_opendan && deno run --config ../deno.json --allow-net --allow-env --allow-read --allow-write \
  --unsafely-ignore-certificate-errors test_agent_ask.ts send "<请求>"     # | answer "<文字>" [--option <id>] | wait | stop

# WebUI 经 zone 网关（SSO 登录；含登录失效后重新登录。Agent 不是 jarvis 时设 OPENDAN_ZONE_URL=https://<agent 名>.<zone>）
cd src/frame/opendan/web && pnpm exec playwright test -c playwright.zone.config.ts
```
