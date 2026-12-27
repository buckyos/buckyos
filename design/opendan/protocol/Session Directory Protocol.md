# Session Directory Protocol

版本 6 · 2026-10-10（2026-10-16 补 TodoList：`todos.json`、`todo_view_rev`；2026-11-02 删 Todo 执行器的 `call.todo` / `entry.todo`，补 `paused` / `resume_run`；同日补 `retry`（可重试错误的退避与上限）与窗口上限）· 由 `libopendan` 反写（`src/protocol/{config,behavior,report,state,summary,worklog,misc,input}.rs`）。Round / Step / Turn 的定义见 [LLM Context readme](../../llm_context/readme.md)；本文的 Turn 规则均为当前实现。

本文定义持久字段、状态提交与恢复。stop / pause / resume 的控制语义、Goal 生命周期与子工作级联统一见 [Session Control Protocol](<Session Control Protocol.md>)；下文保留这些行为对应的存储表示，不另设控制规则。

## 1. 目录结构

```text
<any_parent>/<sid>/                  session 目录，目录名 = session_id；存放一次性产物
  readme.md                          人读：标题 / 目标 / 起源
  report.md                          人读：已接受的最终报告；普通完成时写结束结果
  <产物…>                            一次性产物（相对路径引用）
  .opendan_agent_session/            session 状态：只由 session 锁的持有者写
    session_config.json              启动配置（整文件原子替换）
    state.json                       会话状态 = 提交点（整文件原子替换）
    worklog.jsonl                    严格只追加的历史
    summary.json                     历史压缩状态（首次压缩前可以不存在）
    static.json                      统计（可缺失）
    usage.jsonl                      按模型的用量明细（只追加，可缺失）
    lease.json                       session 锁文件（见 Lease Protocol）
    binding.json                     runtime 绑定（只写一次）
    todos.json                       TodoList（opendan.todo_list/1；可缺失 = 空列表）+ todos.lock（写者排序锁）
    reports/<submission_id>/         报告产物的稳定副本；submission.json：串行 Todo attempt 的报告（不随 run 清理）
    runs/<run_id>/                   xllm run 目录：run.json + snapshots/NNNN.json + .lock
  .runtime/
    bin/                             Session Bin：PATH 第一层（墓碑、会话辅助脚本、.manifest.json）
```

**位置无关**：

1. `.opendan_agent_session/` 中不出现 AgentRoot 路径；只通过 `agent_did` 引用 Agent。
2. 与主机相关的信息只在 `binding.json`（workdir）、`.runtime/` 和 `runs/`（run.json 的 `workdir`）中出现。
3. 没有被持有、没有进行中的 run 时，session 目录可以整体移动；移动后由驱动者更新登记表 `location`（`update_location`，`location_rev + 1`）。在登记表更新之前，runner 必须拒绝推进（登记表 `location` 与实际目录不一致 = 未登记）。
4. 附件引用可以是 session 目录内的相对路径，也可以是 NamedStore 对象 id；不允许绝对路径（`binding.json` 与 `runs/` 除外）。

## 2. session_id（Agent 内唯一）

自动 Session ID 为 `<kind前缀>-YYYYMMDD-N`，例如 `work-20260110-23`、`ui-20260110-24`。日期取分配主机本地日期，编号取同一 Agent 当天已有目录、登记和预留记录中的最大编号加 1，没有时从 1 开始；各 kind 共用当天编号。目录仍为 `sessions/<session_id>/`，节点工作目录也使用这个 Session ID。跨 Agent 的身份使用 `(agent_did, session_id)`，消息队列名称、TurnTask 的幂等键、运行中任务查询均带 Agent 范围。

分配在文件锁内完成，`state/sessions/.ids/` 持久保存身份键到短 ID 的映射。创建者可以先预留 ID，再创建目录；同一身份键在重试、重启、跨日后仍取得原 ID，避免 Goal epoch 或 Todo 派发恢复时产生另一个 Session。`H(args)` = 参数数组按紧凑 JSON 编码（UTF-8、无空白，如 `["work","did:bns:a","app:x@o","k"]`）的 SHA-256 完整小写 hex。

| kind / 前缀 | 身份键规则 |
|---|---|
| work / `work` | 无幂等键时生成随机身份键；带幂等键时用 `work-H("work", agent_did, creator_principal, key)` 预留短 ID |
| goal / `goal` | `goal-H("goal", agent_did, goal_id, epoch)` 预留短 ID（epoch 为十进制字符串）；只由宿主为 Goal 创建（[Agent State Protocol](<Agent State Protocol.md>) §9），普通创建与子 Session 创建都拒绝 `goal` 类 |
| ui / `ui` | `ui-H("ui", agent_did, route_key)` 预留短 ID；`route_key` 是该 Session 绑定的会话（OpenDAN 的 UI Session 用 msg-center 的 `MailboxAddress` 字符串）。未给 `route_key` 的本地对话补一个 `local:<幂等键或 uuid>`。OpenDAN 的多代 UI Session 用 `ui-H("ui", agent_did, route_key, <代次>)` 预留各代短 ID |

字符集：字母、数字、`_ - .`，不以 `.` 开头，长度 1..=200。显式传入的 sid 必须满足同样的约束并由调用方保证在该 Agent 内唯一。

## 3. session_config.json

Schema：`schema/session_config.schema.json`。要点：

```jsonc
{
  "schema": "opendan.session_config/7",
  "config_rev": 1,                    // 运行中可改的字段（订阅）变化时 +1
  "session": {
    "session_id": "...", "agent_did": "did:bns:jarvis.alice",
    "kind": "work | ui | goal", "class": "work",
    "created_at_ms": 0,
    "created_by": { "principal": "app:app2@alice", "via": "app" },
    "driver": { "principal": "app:app2@alice" },   // 推进身份，创建后不变
    "idempotency_key": null, "route_key": null,
    "origin": { "parent_session": null, "intent_ref": null, "reason_messages": [],
                "report": "final | progress | none", "created_by_call": "<run_id>/<call_id>",
                "parent_task": "<创建它的那个 Turn 的 task id，可缺省>",
                "goal": { "goal_id": "g-…", "revision": 2, "epoch": 1, "activation_seq": 3, "at_ms": 0 } },   // Sub Session：父怎么收到汇报、创建它的调用；Goal 派生的 Work 带 goal
    "objective": "...",
    "title": "重写 llm_context 设计文档",            // 可缺省：工作的短名（≤60 chars），create-worksession --title 或 Todo 标题；有 title 时 Turn task 名用它
    "end_condition": { "type": "llm_declares_done | output_schema | max_turns", "detail": {"n": 3} },
    "scope": { "objects": [], "paths": ["ws:snake/src/"] },     // 活动视图的初始声明
    "input_policy": "any | supplement_only | none",
    "acl": { "owner": null, "readers": [], "agent_access": "full | status_only" },
    "task_binding": null,
    "timezone": null,                               // 用户时区（IANA 名），与 Session 绑定；默认半订阅
    "goal": null | { "goal_id": "g-…", "epoch": 1 },  // Goal Session：所属 Goal 与 epoch（定义只在 Goal 里）
    "policy": { "wait_user_msg": "allowed | finish_failed | finish_completed | end_turn",   // Session 模板在创建时解析出的策略（缺省值时省略）
                "observe": "off | events | events_and_active", "load_hints": true,
                "max_process_depth": 4, "max_sub_sessions": 4, "max_session_depth": 2 }
  },
  "prompt": {
    "llm_context": { /* xllm .llm_context 的 JSON 形式（同 schema、严格键） */ },
    "behavior": "plan", "system": "...", "context": ["..."],
    "frozen": { "catalog_rev": "sha256:…", "frozen_at_ms": 0, "frozen_by": "app:xagent@alice",   // 从 Agent 的 behavior 目录冻结（schema behavior_config）
                "identity": { "role": "…", "self": "…", "i18n": {} },
                "behaviors": { "plan": { /* BehaviorConfig */ } } },
    "initial_inputs": [ /* 队列不收 msg 的 Session（input_policy = none）或无队列的 Session：创建时给出的 msg 逻辑记录（≤ 64），发布后不变 */ ],
    "on_init": null, "on_input": null, "on_context_switch": null,   // 输入模板；缺省内建
    "input": { "mode": "batch | single", "media": "reference | inline" },
    "history_render": { "drop_kinds": ["created","turn_started","input_batch","decide","compaction",
                                       "input_rejected","event_dropped","turn_ended"] },
    "history_budget_tokens": null, "compact_ratio": null,
    "context_target_ratio": null      // 中途重写压回窗口的比例；缺省 runner 的 0.30
  },
  "runtime": { "requirement": { "runtime_id": null, "app_tools": [] },
               "tool_plan": null, "env": {},
               "frozen": { "runtime_id": "host", "connector": { "type": "node_executor", "node_did": "did:dev:…", "profile_id": "agent-…" },
                           "revision": 3, "selected_by": "explicit | inherited | private",
                           "caps": { "os": "macos", "arch": "aarch64", "shell": "zsh" },   // 旧会话里的 baseline 读入后忽略
                           "grant": { "ops": ["exec", "read", "…"], "roots": ["/Users/owner"], "computer": "observe", "expires_at_ms": null } } },
  "workspace": null | { "workspace_id": "ws-…", "access": "read_write" },
  "workspace_binding": null | { "workspace_id": "ws-…", "revision": 1, "location_revision": 1, "runtime_host": "host:…", "location": { "runtime_id": "local", "directory": "/abs" }, "access": "read_write" },
  "artifact_id": null,
  "subscriptions": [ { "id": "s1", "mode": "semi | active",
                       "source": { "type": "session", "ref": "<sid>" } | { "type": "object_event", "object": "...", "event": "" }
                                 | { "type": "task", "task_id": "…" } | { "type": "timer", "name": "…" } | { "type": "system", "id": "…" },
                       "watch": ["run_state","outcome"] } ],
  "route_group": null,                         // AICC 路由策略组 ID；子 Session 没有自己的就用最近祖先的（control route_group）
  "channels": {
    "inputs": [ { "kind": "kmsg", "id": "q", "queue": "<urn>", "subscriber": "opendan.<H(agent_did,sid)>" } ],
    "outbound": null | { "to": "<对端或群的 DID>", "to_session": null, "kind": "chat" },  // 回复坐标，创建时固定
    "wake_event": "/opendan/<agent_id>/session/<sid>/input"
  },
  "extensions": { "<app_id>": {} , "opendan": { "behaviors": { "check": { "mode": "switch_context", "prompt": { "system": "…" } },
                                                           "research": { "mode": "fork" } },
                                            "perception_window": {...} } }
}
```

- `prompt.llm_context` 为 `null` 时，参考实现使用 `{"tools":{"enabled":true}}`（buckyos Provider、`llm.chat`、function_call、内置 bash 工具组）。工具预算键为 `max_tool_iterations`（工具迭代，不是推理次数），见 [xllm 协议](../../llm_context/local_llm_context_protocol.md) §9.2。
- `end_condition`：`llm_declares_done` / `output_schema` 在 `Done` 交付最终结果时 finished。`max_turns` 按**已完成**的 Turn（`turns_completed`）计：`Done` 交付最终结果时，算上本 Turn 已完成 `detail.n`（缺省 1）个则 finished，否则本 Turn 记为完成、session 等待下一输入。context 切换、子 context 的调用与返回等内部交接不是 Turn，不占额度。
- `history_render.drop_kinds`：重建历史时不渲染的 worklog 条目种类（审计条目）。重建不截断任何内容（§6）。
- `extensions.opendan.behaviors.<name>`：目标 behavior 的进入配置（§8，schema `behavior_entry`）。进入模式由**目标**决定，没有缺省模式，也没有“同一 run 换 behavior”的普通切换：
  - `mode`（必填）：`switch_context | create_sub_context | fork`。
  - `prompt.system`：该 context 的应用 system prompt（替换会话的 `prompt.system`）；`llm_context`：按顶层键替换 `prompt.llm_context`（模型、工具、限额）。`fork` 不允许声明这两项（fork 保持调用方的 system 与配置）。
  - `prompt.on_init / on_input / on_context_switch`：该 context 的输入模板，按字段覆盖会话的同名模板；`input{mode, media}`：该 context 的消费策略（缺省用会话的）。见 [Session Input Protocol](<Session Input Protocol.md>) §6。
  - `inherit`：新 context 的历史来源，`none`（缺省）| `recent_dialogue`（宿主装配的会话历史：由 worklog 重建的消息，压缩过时为 head + `<history_summary>` + 原始尾巴；未压缩 UI 跨 Turn 续聊见 §6）| `steps`（调用方已完成的 Step，按结构化记录继承，含各 Step 的 `<report>`；仅 `create_sub_context`，且双方都是 behavior loop）。`fork` 总是继承分叉点的完整有效历史，不接受 `inherit`。
  - 会话的初始 behavior（`prompt.behavior`）没有自己的条目时，视为使用会话基础配置的 `switch_context` 目标。交接到其它没有条目的 behavior 是配置错误：当前 Turn 以 `failed` 结束（`last_error.kind = behavior_config`）；发生在子 context 内时作为失败结果交回调用方。
  - 表在每次推进开始时校验，非法（未知 mode、fork 带 system 等）则不做任何推理。旧的 `extensions.opendan.process_modes` 不再接受。
- 工具 `call_behavior({behavior, task})`：在 `prompt.llm_context.tools.tools` 中以 `{"name": "call_behavior"}` 显式装配后，context 可以用工具调用（或 behavior action）发起子 context（目标必须是 `create_sub_context` / `fork`）。调用只登记，交接在调用方的 run 段结束时发生（§8）。只由会话自己的 runner 提供；xllm 不具备该工具，拒绝接手装配了它的 run。
- `session.policy`（版本 6）：Session 模板（`work / ui / goal`，`agent.toml [session.<class>]` 可覆盖）在创建时解析的结果，随配置冻结。
  - `completion`：`natural`（缺省）沿用普通 function-call `Done` 和已获准结束报告的 end_condition；`explicit_report` 仅获准的结束报告可正常关闭 Session。普通 Done 完成 Turn：有输入队列则等待，无队列则 `finished + failed`、`missing_end_report`。`agent.toml [session.<class>] completion` 可覆盖模板值。
  - `wait_user_msg`：`WAIT_USER_MSG` 在该 Session 的含义。`allowed`：Turn 保持打开等输入（已交付回复则完成该 Turn）；`finish_failed`：Turn 以 `failed` 关闭、Session `finished + failed`，`last_error.kind = needs_user_input`，问题写入 report（不影响工具 / task 等待）；`finish_completed`：按交付结果处理；`end_turn`：没有人此刻回答，Turn 以 `completed` 关闭（带着它的问题），Session 不结束、继续等下一个输入（Goal Session）。
  - `observe`：`off` 不注入半订阅快照；`events` 注入快照；`events_and_active` 另在受控输入里给出活动 Session 列表。`load_hints`：是否装配 hints。
  - `tick_secs` / `tick_max_secs`：等待中的多 Turn Work 的 timer 间隔。上一次回复之后 `tick_secs` 出第一次（0：没有），连着的每一次 tick 让间隔翻倍，封顶 `tick_max_secs`；取入任何别的输入（runner 的纠正不算）后从 `tick_secs` 重新开始（`state.task_watch.ticks`）。缺省 30 / 600。
  - `waits_idle`（缺省 false）：名下什么都没在跑时，Work 的回复在被纠正一次之后算等待，不以 `missing_end_report` 失败；`state.task_watch.idle` 记下这次等待，timer 照常给，取入别的输入之前不再纠正。
  - `max_life_secs`（缺省 0，不限）：Work 从创建起最多活多久。到点后的每个 Turn 都是收尾（见“run 的预算”），它不再等任何东西。
  - `max_process_depth`：`process_stack` 上 `caller` 帧的上限（子 context 嵌套）。`max_sub_sessions` / `max_session_depth`：同时未结束的子 Session 数与子 Session 的嵌套深度；创建时校验，超限拒绝。
- `session.origin.report`：父 Session 怎么收到这个子 Session 的汇报（由创建者选择）：`final` = 需要关注（等输入 / 等决定）与结束；`progress` = 另加进度；`none` 或缺省 = 不推送，父只能读登记表。父对子的关注是隐式的（按 `origin.parent_session` 查登记表），不需要订阅，父也不需要输入队列，见 [Session Input Protocol](<Session Input Protocol.md>) §10。
- `prompt.frozen`（版本 5）：Session 构造时从 Agent 的 behavior 目录（[Agent State Protocol](<Agent State Protocol.md>) §7）冻结的身份文本与 behavior 配置。范围 = 入口 behavior + `meta.next` 声明的闭包；之后目录的修改不影响该 Session。冻结同时为每个 behavior 生成 `extensions.opendan.behaviors.<name>`（`mode / prompt / input / llm_context / inherit`；入口 behavior 未声明进入模式时为 `switch_context`，其它 behavior 未声明是配置错误），应用提供的同名条目与之不同则拒绝。创建者读不到目录时留空，由驱动者在首次推进（绑定之后、任何推理之前）冻结并替换配置（`config_rev + 1`）；首次用到闭包之外的 behavior 时补冻结（`config_rev + 1`，worklog `control_applied{command: behavior_frozen}`）。有 `frozen` 的 Session 的 system 段只来自冻结材料与配置；既没有 `frozen` 又读不到目录时 RecoveryBlocked，不猜。未采用冻结的 Session 仍直接使用 `extensions.opendan.behaviors`。
- Goal Session（`kind = goal`，模板 `goal`）：`turns = unbounded`、`wait_user_msg = end_turn`、有输入队列、`observe = events_and_active`、`load_hints = true`，隐式主动订阅 `_goal_activation`（`source = system:goal`）。一个 Activation = 一个逻辑 Turn；Session 只随它的 Goal 结束（§4 `state.goal`）。模板槽 `prompt.goal_activation`（behavior 的 `prompt.goal_activation` 覆盖）是 Goal 头的模板，变量 `goal`（缺省用内建 XML `<goal_activation …>`）。
- `prompt.initial_inputs`（版本 5）：队列只收控制命令的 Session（`session.input_policy = none`，例如纯 Work）以及没有队列的 Session 的首批输入。队列收 msg 的 Session 不能带它（首批消息投进队列）。只允许 `msg` 记录；Runner 把它当作只读输入源 `_bootstrap`（index 从 1 起），按同样的路由、消费策略与 receipt 消费，`state.inputs["_bootstrap"]` 记录进度，确认是空操作。有输入队列的 Session 不使用它（投递到队列）。
- 输入队列是可选的：`channels.inputs` 为空的 Session 不能被投递（`post` / 队列型控制返回错误），stop 由驱动进程自己发起，等待工具 / task / 子 Session 仍靠轮询推进。

## 4. state.json（提交点）

Schema：`schema/session_state.schema.json`。

```jsonc
{
  "schema": "opendan.session_state/6",
  "rev": 17,                                   // 每次提交 +1
  "writer": { "runner_id": "rn-…", "principal": "app:app2@alice", "host": "host:…", "pid": 1234, "lock_epoch": 42 },
  "run_state": "created | ready | running | waiting | finished",
  "wait_children": ["<sid>"],   // 等待中的 Session 还要听取的子 Session（run 为它们保活，或结束被它们挡住）；在跟的 task 在 watched_tasks。不再有 waiting_for：等什么由这两者与 run_state 表达，登记表只给一位 needs_input
  "outcome": null | "succeeded | failed | stopped",
  "acceptance": "n/a | pending | accepted | discarded",
  "latest_report": null,  // 最近顶层 context 的 ReportSubmission；子报告仅保留在子 run
  "final_report": null,   // 已交付的顶层结束报告；与阶段报告分开
  "result": null | { "answer": "...", "answer_ref": "report.md", "artifact_ref": {...}, "discard_report": {...} },
  "turn_seq": 5,                               // 最近打开的 Turn 编号（第一个输入批次之前为 0）
  "open_turn": null | { "index": 5, "run_id": "…", "input_seq": 3, "hook": "on_input",
                        "inputs": ["q#121"], "has_msg": true, "msg_keys": ["cymsg:…"], "at_ms": 0 },   // 进行中的 Turn；(run_id, input_seq) = 打开它的输入批次；has_msg：输入里有消息（不只是事件），为 false 时省略；msg_keys：其中各条消息的 key（ObjId），control(retract) 按它认出要撤回的输入是不是这个 Turn 的，空时省略
  "turns_completed": 4,                        // 以 completed 关闭的 Turn 数
  "current_behavior": "plan", "process_entry": "plan",
  "process_stack": [ { "entry": "plan", "role": "parked | caller", "run_id": "…",
                       // role = caller 时：它等待的子 context
                       "call": { "mode": "create_sub_context | fork", "behavior": "research",
                                 "trigger": { "kind": "behavior" } | { "kind": "tool", "call_id": "…", "task_id": "subctx:…" },
                                 "task": "…" },
                       "turns": [...], "flushed_message_count": 0, "flushed_step_index": 3,
                       "flushed_input_seq": 1, "flushed_epoch": 0, "applied_input_seq": 1,
                       "handover_at_ms": 0 } ],
  "bootstrap_done": true,
  "topic": { "title": "", "tags": [] },
  "live_run": null | { "run_id": "…", "turns": [ { "turn": 5, "inputs": ["q#121"], "events": ["obj:doc-1:8"],
                                                   "hook": "on_input", "input_seq": 3, "at_ms": 0 } ],
                       "applied_input_seq": 3, "flushed_message_count": 0, "flushed_step_index": 0,
                       "flushed_input_seq": 0, "flushed_epoch": 0, "process_entry": null, "handover_at_ms": 0 },
                       // flushed_message_count / flushed_step_index / flushed_epoch / handover_at_ms 为 0 时省略
  "last_run": "…",
  "worklog": { "committed_seq": 340, "committed_bytes": 1048576 },
  "inputs": { "q": { "acked_index": 118, "consumed_above": [121], "accepted": [120] } },
  "recent_keys": ["cymsg:…"],                  // 有界（256）去重缓存
  "subscription_cursors": { "s1": { "rev": 15, "view": {...} } },     // 只有拉模式（session 订阅）的游标
  "pending_events": [ /* 已接收、尚未注入的半订阅状态；见 Session Input Protocol §5 */ ],
  "reply": null | { "route": "message", "to": "…", "to_session": null, "kind": "chat", "reply_to": "cymsg:…", "tunnel": null }
                | { "route": "parent_session", "session_id": "…" },   // 默认回复路径
  "outbox": [ { "key": "<sid>:<turn>:<run_id>:<n>", "msg": { /* 完整的 MsgObject，含 created_at_ms */ }, "turn": 3,
                "purpose": "reply | placeholder | final_edit | notice",
                "status": "pending | sent | failed", "msg_id": null, "deliveries": [], "error": null,
                "attempts": 0, "updated_at_ms": 0 } ],                 // 出站消息，见下
  "watched_tasks": ["<task_id>"],              // Session 在跟的后台 task：保活 run 等的，以及已结束 run 留下的；结束时作为 task 结果输入交回
  "perception_seq": 88, "reported_rev": 17,
  "activity": { "summary": "…", "touching": [ { "kind": "path", "ref": "ws:…", "mode": "write", "since_ms": 0 } ], "heartbeat_ms": 0 },
  "one_line_status": "…", "last_error": null,   // Turn 开着时是实时一句话（调用带 intent 就是 intent，否则 running <tool> / waiting for N task(s) …），Turn 关闭、结束时写结局句
  "pending_decision": null, "stop_requested": false,
  "turn_stop_requested": false,                // 只停当前 Turn（control(stop, scope = turn)，或 Goal Session 收到的任何 stop），false 时省略
  "paused": { "source": "user", "at_ms": 0, "reason": "…", "by": "…", "in_run": true },   // 暂停：不再推理，直到 resume（缺省省略）。source：user（control(pause)）| parent（父 Session 被暂停）| interrupted（宿主重启时它正在工作，§10）| goal（它的 Goal 休眠了）| budget（它的 Goal 预算用完了）| queue（一次只做一件的对话里排队，§7.1），见 Session Control Protocol §5；in_run：暂停打断了 Turn 内的 run
  "resume_run": false,                         // resume 之后，被暂停在 Turn 内的 run 从检查点接着推理（运行时清除；false 时省略）
  "retry": { "attempts": 2, "since_ms": 0, "not_before_ms": 0, "applied_input_seq": 3 },   // live run 连续停在可重试错误：已排的重试次数、第一次的时刻、下次推理不早于、当时 run 收到的批次数（缺省省略），见 §7“run 的预算”
  "goal": null | {                             // Goal Session：它拥有的 Goal State 与进行中的 Activation，见下
    "goal_id": "g-…", "epoch": 1,
    "state": { /* opendan.goal_state/1，与本次提交一起落盘 */ },
    "published_rev": 7,                        // 已发布到 state/goals/<id>/state.json 的 state.rev
    "unwritten": [ /* 已提交、尚未追加到 activations.jsonl 的 Activation 记录 */ ],
    "activation": null | { "seq": 3, "goal_revision": 2, "reasons": [ … ], "started_at_ms": 0,
                           "usage_offset": 1834, "budget": { "max_total_tokens": 300000, "max_runs": 6 },
                           "early": true,               // Goal 的前几次 Activation 之一：预算已放宽，这几次的 Round 不计入周期预算（false 时省略）
                           "absorbed": ["work-…"] },
    "ending": null | { "end": "archived | achieved | restarted", "outcome": "stopped | succeeded", "reason": "…", "cascade": true } },
  "internal_continuation": null, "process_result": null,
  "todo_view_rev": 7,                          // 顶层 context 最近一次在输入批次里看到的 TodoList 修订号（0 时省略）
  "finished_at_ms": 0,                         // 置 finished 的那次提交的时刻（未结束时省略）；updated_at_ms 之后还会被提交覆盖
  "updated_at_ms": 0
}
```

规则：

- 同一次提交的其它内容（worklog 追加、report.md、run 快照、static）都**先于** state.json 写入；state.json 用原子替换发布。读者看到新的 `rev` 时，它引用的内容一定已存在。
- `worklog.committed_*` 总是等于提交时 worklog 的末尾；其后的内容是未提交尾部。
- `process_stack`：`parked` 帧是经 SWITCH_CONTEXT 离开、等待再次进入的 context；`caller` 帧是子 context 的调用方，子 context 返回时出栈。子 context 不做 SWITCH_CONTEXT，所以栈的形状总是若干 `parked` 帧之后跟调用链上的 `caller` 帧；最后一帧是 `caller` 时，`live_run`（或即将新建的 run）就是它的子 context。`caller` 帧最多 4 层。
- `process_result`：子 context 交回调用方的结果 `{behavior, result, status: ok | failed | needs_user_input, next_action_id, next_step_index}`；工具触发的调用另带 `call_id`（§8）。function call 循环里工具触发的结果不经过它：返回的提交把结果写进调用方的快照，替换这次调用的占位结果，并设 `resume_run`。执行串行 Todo 的调用带 `todo = {todo_id, attempt}`，`result` 只是一句话结果与 `todo show` 指引，不带 `submission`（报告按需读取）。
- `todos.json`（TodoList，[Agent TodoList](<../Agent TodoList.md>)）：写者是本 Session 的驱动者及其 run 的工具进程（`agent-session todo …`），以 `todos.lock` 排序，整文件原子替换；子 Session 不写父列表。attempt 由宿主在 drive 开头、每个输入批次边界与推理前的背景观察里按登记表回写（同一批次交付某个子 Session 的结束之前再对账一次），回写之后立即调度就绪的 Todo。`todo_view_rev` 随批次 receipt（`extra.todo_rev`）提交。
- `handover_at_ms`：本 state 已提交的交接记录（run.json `handover.at_ms`）的时间戳；带相同时间戳的记录不是待办的转移（§7、§8）。
- `live_run` = 未结束的 run；`last_run` = 最后一次结束的 run（保留其 llm context 状态）；`process_stack[].run_id` = 挂起的 process 的 run。三者之外的 run 目录可以删除（§7）。
- `outbox`（出站，驱动者配置了出站 sink 时才产生）：Turn 关闭的那次提交里，由 `reply` 给出信封、sink 填内容，生成完整的 MsgObject 连同幂等键写入，`status = pending`；`created_at_ms` 在这里定死。提交之后驱动者把 `pending` 条目按序交给 sink：成功 → `sent`（记 `msg_id` / `deliveries`）；被拒 → `failed`（记 `error`，不重试）；没送到 → 保持 `pending`，`attempts + 1`，退避后由之后的 drive 原样重发（同一个键、同一个 MsgObject，ObjId 不变）。发送失败不让 Turn 失败，也不阻塞后续输入；排在它后面的条目等它。`channels.outbound` 存在而 `reply` 的 `to / to_session / kind` 与它不一致时，条目直接记为 `failed`（`route_mismatch`），不发送。有父 Session 的 Session、以及回复对象是 Agent 自己时不产生条目。已结束（`sent` / `failed`）的条目保留最近 16 条供展示。
- `route_fallbacks`：AICC 推理响应 `route_trace.fallback` 说明回答不是用途自己的模型给的（`coverage`：用途没有模型，由兜底 LLM 回答；`unavailable`：用途的模型不可用，按不可用策略换了模型）。每个 Session 对每个（用途，模型）只记一条 `{kind, usecase, model, replaced?, turn?, at_ms}`，在之后的第一次提交写入；有消息回复路径的 Session 同时在 outbox 里放一条 `notice`（宿主有文案时，键 `<sid>:route_fallback:<usecase>:<model>`），先于该 Turn 的回复发出。
- `outbox[].purpose`（可缺省，缺省为 `reply`）与占位：`reply` 是 Turn 的回复作为独立消息；`notice` 是上面的兜底提示；`placeholder` 是 Turn 进行中发出的占位（键 `<sid>:<turn>:placeholder`）；`final_edit` 是以 `relates_to = {rel: edit, target: <占位 ObjId>}` 替换占位的回复。占位只在 Turn 绑定了 task、由消息打开、打开超过 `placeholder_delay`（默认 3 秒）或已发生首次工具调用、且 sink 给出占位消息（宿主有文案、目标可编辑）时产生。Turn 关闭时：占位从未交给 sink（`pending` 且 `attempts = 0`）则撤销占位、回复照常独立发出；否则回复是 `final_edit`，sink 没有正文可给时用结束摘要收尾。占位被拒或放弃后，同一 Turn 的 `final_edit` 改回 `reply`。Turn 的 task id 以顶层扩展字段 `agent_task = {task_id}` 写在锚点消息上（占位，或没有占位时的回复本身），edit 不带。
- `turn_tasks`（驱动者配置了 task 钩子 `TurnTaskSink` 时才产生）：`{turn, task_id, has_msg, opened_at_ms, placeholder?, closed?, summary?, error?, reported}`。Turn 打开后幂等创建 task（键 = `(session_id, turn)`）并写入绑定；关闭 Turn 的那次提交写 `closed`（TurnStatus）与结果摘要；task 服务收下终态后 `reported = true`，没送到则由之后的 drive 重试。绑定独立于 outbox 的清理，已上报的保留最近 64 条。task 创建失败的 Turn 没有绑定，也就没有占位，回复照常。子 Session 的 `origin.parent_task` 取自创建它时父 Session 打开的 Turn 的绑定，它的每个 Turn 的 task 都以此为父。
- `run_state` 迁移：`created → ready ⇄ running ⇄ waiting → finished`；进入 finished 后不能回到 running。`paused` 是独立的控制字段，不是 `run_state` 的一个值；run.json 的 `status = paused` 也可能只是等待依赖或上下文交接，不能据此判定 Session 被用户暂停。控制只能由驱动者执行，其它参与方投递 control，作用域与合法状态见 [Session Control Protocol](<Session Control Protocol.md>)。
- `goal`（Goal Session）：首次推进时从 `state/goals/<id>/state.json` 载入（文件不存在 → 初始 Goal State；文件仍是更早的 epoch → 宿主尚未准备，拒绝推进）。之后 Goal State 只在本 Session 的提交里改变（`state.rev + 1`）：打开 Activation 的 receipt（`extra.goal_activation`）写入 `activation`；消费某个 Work 的结束（`_child` finished）把它记入 `state.absorbed` 与 `activation.absorbed`；`control(goal_skills)` 改 `state.current_skills`；关闭 Turn 的那次提交取出 `activation`、按 Goal 结果更新 Goal State、把 Activation 记录放进 `unwritten`。提交之后驱动者发布（`write_state`，再按 `(epoch, seq)` 追加 `unwritten`），最后提交 `published_rev` 与清空的 `unwritten`；中途崩溃由之后的 drive 补写，只写一次、不重新推理（fixture 16）。`ending` 由 Goal 的状态闸门写入（Goal 归档 / 达成 / 进入新 epoch），随后按 `stop_requested` 的路径在下一个提交点结束 Session（`outcome` 取 `ending.outcome`；`cascade = false` 时不向子 Session 投递 stop）。

**逻辑 Turn**（当前实现）：Turn = AgentSession 的一次逻辑 Input → result，与 run、`LLMContext` Outcome、输入批次 `(run_id, input_seq)` 都不一一对应，不能用 run 数或 Outcome 数推算 Turn 数。

| 规则 | 行为 |
|---|---|
| 打开 | 没有打开的 Turn 时提交的输入批次打开新 Turn（`turn_seq + 1`，receipt `opens_turn = true`）：bootstrap 的 `on_init`、msg / Input event 的 `on_input` |
| 继续 | SWITCH_CONTEXT、子 context 的调用与返回（交接是 `on_context_switch` 输入批次；子结果以 `<process_result>` 进入调用方的交接批次，function call 循环里工具触发的结果则是这次调用的工具结果，调用方 run 接着推理）、半订阅快照（它是受控输入批次的一部分，不独立计 Turn）、可恢复挂起（未要求 stop 的 Interrupted、可重试的 Runtime / 暂时性错误使 run paused 并按退避重试、ContextLimitReached）、run 为它启动的工作保活（见下）、上下文上限的 history epoch 重写、重启与崩溃恢复都不改变 `open_turn`；Turn 打开期间消费的 msg / event 加入它（`open_turn.inputs` 追加） |
| 关闭 | 只由 session 决定（run 结束时的 `finish_run`，或 stop），与 `open_turn = null`、worklog `turn_ended` 同一次提交；run 启动的工作仍在运行时 run 保活、不关闭。`Done` 交付结果 → `completed`（再按 `end_condition` 判定是否 finished）；`WAIT_USER_MSG` 只在本 run 已交付答复（快照 `last_report` 非空）时 `completed`，否则 Turn 保持打开，下一条输入加入它；不可重试错误 → `failed`；预算耗尽 → `budget_exhausted`（这两种情况下，`wait_user_msg = finish_failed` 的 Session 没有下一条输入可以补救，同一次提交里 `finished + failed`，`one_line_status` 带错误信息，父 Session 按结束事件得知）；`control(stop)` → `stopped`。fork 子 process 结束（`process_done`）不关闭 Turn |

- 条目归属的 Turn：有 `open_turn` 时为其 `index`，否则为 `turn_seq`。`turns_completed` 只计 `completed`。
- Goal Session：一个 Activation 就是一个 Turn（`seq = turn index`）。打开它的批次第一条消息是 Goal 头（receipt part `goal_activation`），头里的外部读取（Goal 定义、Goal State、Work 的登记表状态、预算）在批次提交前完成并冻结在消息里，恢复时不重复装配。Session 只在有输入时推进（bootstrap 也要等一个运行机会），Goal 暂停时不打开新 Turn（输入留在队列，已打开的 Turn 跑到自然结束）。任何结束 Turn 的情况（最终 report、`WAIT_USER_MSG`、预算耗尽、不可恢复错误、stop）都只关闭 Turn：`run_state = waiting`（等下一个运行机会，`needs_input = false`），Session 不结束、`last_error` 不保留（错误进 Activation 记录与 Goal State）。最终 report 可以在 Goal 派生的 Work 未结束时提交。每次新建或续跑 run 之前检查 Activation 预算（tokens 取 `usage.jsonl` 中 `usage_offset` 之后的记录，runs 为其中不同的 run_id）：用尽则以 `budget_exhausted` 关闭 Turn；新 run 的 `max_total_tokens` 不超过剩余额度。
- Sub AgentSession 是另一个 session，有自己的 Turn；父子 session 的 Turn 不合并计数。父 Session 将要成功结束、而仍有 `origin.report` 不为 `none` 的子 Session 未结束（或其结束尚未交付给父）时不结束：run 保活，Turn 保持打开，`wait_children = [sid…]`；子的结束作为受控输入注入同一个 run、并入同一个 Turn（多 Turn 的 Work Session 由回复关闭 Turn，子的结束打开下一个）。创建、汇报与等待见 [Session Input Protocol](<Session Input Protocol.md>) §10。
- **保活**：loop 里不等待。behavior 的 Yield（Step 没有 actions、不是结束报告、没有 next_behavior；阶段 `<report>` 可有可无）立即结束本段；function call 的回复（`Done`）同样如此。这时本 run 启动的工作若还没结束——它交出的 task（run.json `host.extra.tasks`，`session:` 之外）仍在运行，或它在等的子 Session 未收齐（它 `wait` 过的 `session:<sid>`；顶层 context 的 Yield、或 Session 将要成功结束时，是所有需要汇报而未收齐的子 Session）——宿主不结束 run：`live_run` 保留，run.json `status = paused` 并在同一次写入记 `host.extra.kept`；本 run 已产生的历史写入 worklog，末尾 `outcome.kind = wait`；state 提交 `run_state = waiting`，task 记入 `watched_tasks`、子 Session 记入 `wait_children`，Turn 保持打开（多 Turn 的 Work Session 这次回复关闭 Turn，run 仍保留）。之后到达的输入（task 结果、子 Session 的结束、新消息）以输入批次注入同一个 run 的快照，Step 编号接续。正在运行的工作优先：因缺少结束报告本会失败（`missing_end_report`）的回复也先等它。交接到 Todo 执行器而没有就绪 Todo、但有未收齐子 Session 时同样按保活等待。
- 没有在运行的工作时按原规则裁决：结束报告与普通 `Done` 关闭 Turn 并按完成策略处理；Yield 结束 run，阶段报告就是回复，一个只有阶段报告、会使 Session 就此结束的 Yield 以 `missing_end_report` 失败。`policy.waits_idle` 的多 Turn Work 例外：被纠正一次之后的普通回复保活 run、关闭 Turn（`run_state = waiting`，`task_watch.idle = true`，`needs_input = false`），由它的 timer 或别的输入打开下一个 Turn。
- **结束报告与 TodoList**：顶层结束报告在 `todos.json` 未收敛（有 Todo 在执行、pending、最新结果未 Review 或为 need_evidence）时被拒绝，可修正。

**static.json**（统计，可缺失；`schema/session_static.schema.json`）：`{input_tokens, output_tokens, total_tokens, rounds, rounds_failed, rounds_interrupted, turns, runs, tool_calls, busy_ms, cost, updated_at_ms}`。

- `rounds`：本 runner 经 run 的 `LlmClient::infer` 发起的推理尝试数（成功、失败、中断都计；provider adapter 内部的重试算一次），每个 outcome 后累加；`rounds_failed` / `rounds_interrupted` 是其中返回错误 / 被中途放弃的部分。历史摘要（压缩）推理不是 Round，不计入；xllm 接手 run 后发起的推理只计入该 run 的 `run.json usage.llm_requests`（§7）。
- `turns` = 已完成的 Turn 数（`state.turns_completed`）；`runs` = 已结束的 run 数。Round、Turn、run 三个计数互不推导。

**usage.jsonl**（按模型的用量明细，只追加，可缺失；`schema/usage_record.schema.json`）：每个成功返回且带用量的 Round 一行 `{at_ms, model, run_id, input_tokens, output_tokens, total_tokens, budget_exempt?}`（`budget_exempt`：Goal 前几次 Activation 里的 Round，不计入 Goal 周期预算和 Agent 总量，只在 true 时写，见 Agent State Protocol §9.4）。`model` 是 provider 报告的实际模型（AICC 路由的 `final_model`），没有时是请求的模型别名。由持有 session 锁的驱动者追加，写入失败只记日志、不影响 Round；末行不完整时读取方跳过。历史摘要推理与 xllm 接手后的推理不写入（同 `rounds`）。它只用于按模型、按时间窗口的统计，总量仍以 `static.json` 为准。

**report.md**（finished 时写入）：标题 `# Report — <objective 首行>`，随后 `- session:`、`- outcome:`、`- turns: N`（已完成的 Turn 数）和答复正文。

## 5. worklog.jsonl

每行一条 `{"seq": n, "t": "<kind>", …}`，`seq` 从 1 开始严格 +1。Schema：`schema/worklog_entry.schema.json`。

| t | 写入时机 | 字段 |
|---|---|---|
| created | 创建 session（第 1 条） | session_id, kind, by, objective, at_ms |
| turn_started | run 结束 / 挂起 / 保活 / 中途重写时批量写 | run_id, turn, input_seq, inputs[{src,index,key,kind}], events[]（本批快照注入的半订阅状态版本的 key）, hook, at_ms：打开 Turn 的输入批次 |
| input_batch | 同上 | run_id, turn, input_seq, inputs[], events[], hook, at_ms：加入已打开 Turn 的批次（交接、fork 返回、补充输入） |
| user_message | 同上 | run_id, turn, content：批次的每条消息一条（Goal 头在前，半订阅快照其次，受控输入在后），只记文本块；brief?：成为历史后代替它的一行（Goal 头：`goal activation <seq> of goal <id> (revision <r>) …`），重建历史时用它代替正文 |
| assistant_message | 同上（只用于 function call run） | run_id, turn, assistant, tool_calls[{call_id, tool, args(键排序), effect}]：一次模型 response（一个 Round）及其原生工具调用；不是 Step |
| step | 同上（只用于 behavior run） | run_id, turn, step_index, behavior?, assistant, actions[{call_id, tool, args(键排序), effect}], correction?（解析失败 / 策略拒绝产生的合成纠错 Step 为 true，缺省 false） |
| action_result | 同上 | run_id, turn, call_id, status(ok/error/unresolved/cancelled), result：模型看到的原生工具结果（function call，`[not executed]` / `[unresolved…` 记为 unresolved，`[cancelled]` 记为 cancelled）或 action 结果（behavior）；可选 title、summary、dedup_key、hint_once_keys、dedup_of：结果信封的这些字段（被 dedup 替换的结果记它重复的调用），重建历史时分级与重建 hint 账本用。function call run 的信封 meta 在调用时记进 run.json `host.extra.results`（按 call_id），flush 时写入 |
| outcome | run 结束 / 挂起 / 保活 / 中途重写 | run_id, turn, kind（run 结束：done/wait/process_done/budget/error/stopped；随 Turn 结束、没有返回的子 context：process_ended；run 为它启动的工作保活：wait；显式暂停：paused；process 挂起：suspended；中途重写：context_rewritten）, next_behavior?, report?, error?, call_id?（工具触发的子调用的 suspended / process_done / process_ended：那次调用）。其它可恢复挂起的快照与恢复规则见 §7、§10；outcome 描述本段执行的结局，不单独决定 Session 是否暂停或 Turn 是否关闭 |
| turn_ended | 关闭 Turn 的同一次提交 | run_id（stop 时没有 run 则为空串）, turn, status(completed/failed/budget_exhausted/stopped), at_ms |
| compaction | 生成新 summary.json | summary_start_seq, made_by |
| decide | 应用 decide | decision, by, report |
| input_rejected | 输入被拒绝但标记为已消费 | input{src,index,key,kind}, reason（拒绝原因名）, detail? |
| event_dropped | 事件被消费但不进入上下文也不进 `pending_events` | input, reason（`unsubscribed`：没有匹配的有效订阅；`watched_task`：只说明 Session 在跟的某个 task 有变化，只触发查询，它的结束以 task 结果输入交回） |
| control_applied | 应用 control | input, command, detail |

- **身份**：输入批次 = `(run_id, input_seq)`，Turn = `turn`（session 内编号），behavior Step = `(run_id, step_index)`，工具调用 / action = `call_id`。fork 子 run 延续父 process 的 step 编号（继承的 step 不重写），independent context 有各自的 run 与 step 编号，所以 `step_index` 在 session 内不全局唯一。`outcome` 记录 session 对一次运行结果的解释，不等于 Turn 结束；Turn 关闭只看 `turn_ended`。
- **只追加**：已提交部分从不改写；唯一允许的修改是恢复时截掉 `committed_bytes` 之后的尾部（先于读取任何新输入）。
- **run 进行中的历史只在 runs/**：run 结束、挂起或保活时，从快照一次性生成尚未写入的条目追加（一次 fsync），随后提交 state。
- **文件顺序 = 提交顺序**：run 进行中应用的 control 等条目在发生时追加，因此会出现在该 run 的历史之前。
- **读取**：运行时只从 `committed_bytes` **反向**读（按块，由新到旧），读到 `summary.start_offset` 或预算用尽即停；正向读取只用于压缩的有界区间和审计。

## 6. summary.json 与下一次 llm_context

```jsonc
{ "schema": "opendan.session_summary/3",
  "history_summary": "…", "keep_exact": ["+1 (408) 555-0100", "3f2a9c1e"],
  "head_end_seq": 6, "head_end_offset": 1830,      // head：此前的条目原样保留（0 = 没有 head）
  "start_seq": 301, "start_offset": 912384,        // 原始尾巴的起点
  "renderer": "libopendan.history/5",
  "made_at_seq": 318, "made_by": "context_limit | ratio | manual", "updated_at_ms": 0 }
```

- 缺失时等价于没有 head、没有摘要、`start_seq = start_offset = 0`。
- 下一次 llm_context（没有 live_run 时）= system（身份 + 不可覆盖约束 + 应用 prompt + context + objective + xllm 能力/协议段）+ 按 `inherit` 装配的历史；本次的输入由 run 的第一个输入批次（`<session_input hook=… time=…>` 消息 + receipt）注入。
- 历史由 worklog 重建为消息（`libopendan.history/5`）：`user_message` → user 消息（有 `brief` 时用 brief）；`assistant_message` → assistant 消息与原生工具调用，各 `action_result` → 对应的 tool 结果；`step` → assistant 文本 + 一条 `<<last_step_action_results behavior="…" step="N">>` user 消息；`report_delivery` → assistant 文本（交付它的那次 report 调用参数换成交付引用，正文只出现一次）。behavior 上下文没有原生工具：function call 的调用列在 assistant 文本里，结果放进同样的 `<<last_step_action_results>>` 消息。`outcome`（error / budget / stopped / process_done / suspended）与未被 `drop_kinds` 排除的其它条目作为一行说明进 user 消息；`done` / `wait` / `context_rewritten` 和带 `call_id` 的 outcome 不渲染。已返回的子 context 只留它的 `process_done` 结果。同一 run、同一 `call_id` 后来的 `action_result`（子 context 交回的结果，或随 Turn 结束的收尾结果）替换先前渲染的结果。不渲染的还有：格式纠正消息和它前面被拒的回复（只留最后一次尝试；UI 会话沿用上一个 run 的消息时同样去掉），以及紧挨在同一 run 的 `suspended` 之前、不带工具调用的 assistant 消息（被交接丢弃、没有发出的回复）。缺结果的工具调用补一条 `[no result recorded]`，工具调用等待结果期间到来的输入排在结果之后。工具结果照模型当时看到的文本重建；只有压缩时，或新 run 重建而距上一个 run 已超过 `prompt_cache_idle` 时，才按位置分级：最近 8 轮原样，再往前 16 轮用 `summary`，更早的用 `title`，并附 `agent-session read-session <sid> --turn <n>`；分级后装得下就不调用摘要模型（[AgentToolResult 协议](<../../llm_context/agent_tool/agent_tool_result_protocol.md>)“历史里的分级”）。新 context 的 hint 账本由它完整显示的结果重建，写进新 run 的 `host.extra.results`。
- 有摘要时历史 = head（`[0, head_end_offset)` 的条目）+ 一条 summary 消息 + 起点之后的原始记录。summary 消息：

  ```text
  <history_summary>
  …
  </history_summary>
  <keep_exact>
  - …逐字保留的字符串…
  </keep_exact>
  Everything before this point was compressed; files in the session directory are intact — re-read only what you need
  ```

  最后一行是固定说明，不是摘要，也不进 worklog。
- UI Session 的 `function_call` context 在已关闭的 Turn 之后继续同一 context、继承 `recent_dialogue` 且摘要不比那个 run 新（没压缩过，或压缩在它结束之前）时，历史直接取 `last_run` 快照 `state.accumulated` 的非 system 消息列表。消息顺序、角色与内容原样保留，包括工具调用 / 结果和媒体。这些消息进入新 run 的 `request.input`，随新快照持久化；flush 只追加新 run 产生的部分，因此清理旧 run 不会丢失续聊前缀或重复写入 worklog。超过触发线时改用上面的 worklog 重建并压到目标线。
- 聊天（UI Session）跨轮的历史跟着模型窗口：触发线 = 窗口 × `context_yield_ratio`（0.80）− 前缀，目标线 = 窗口 × `context_target_ratio`（0.30）− 前缀（不超过触发线的一半），新 run 装配历史和 run 结束后的压缩都用它。会话显式写了 `history_budget_tokens`、窗口未知、或不是聊天时，用固定预算（装配用 `history_budget_tokens`，run 结束后超过 `compact_ratio` 就压到一半）。
- 摘要块之后的固定行：读原文的命令（`read-session <sid> --turn <n>`）和本会话用 `ctl perceive` 记下的感知（`summary.json` 的 `perceptions`，压缩时从 worklog 取最新 40 条，带引用和 Turn），不靠摘要模型保留。
- 提示词重新冻结（`control_applied{prompt_refrozen}`，`reason`）：压缩之后的下一个新 run；或空闲超过 `RunnerOptions.prompt_cache_idle`（1 小时，provider 的自动缓存已失效）回来而且提示词有变化时，这时历史超过目标线就先压到目标线。提示词没变不重建。
- `history_budget_tokens` 是给新 run 装配历史时的预算；run 中途因上下文上限重写时它只是历史的下限，目标由窗口决定（§7“上下文上限中途重写”）。
- 压缩只有一种：agent_tool `llm_compress`（见 [LLM Compress](<../../llm_context/LLM Compress.md>)）。历史超预算时，整段（head + summary + 起点之后的全部记录）交给它，压成 `head（开场输入 + 第 1 轮）+ 一块滚动合并的 summary + keep_exact + 按预算填满的原始尾巴`；结果写 summary.json（summary、keep_exact、head 的终点、尾巴的起点）并追加一条 `compaction` 条目后提交，从不改写 worklog。摘要用 AICC 别名 `llm.summarize`，不计入 Round 统计。
- 运行时只从提交末尾反向读到 `start_offset`，预算先于起点耗尽时才把这一段完整读一次去压缩；head 是开头的有界区间。summary 与原始记录之间不留空洞：尾巴的起点就是 summary 覆盖范围的终点。
- 确定性只在同一 `renderer` 版本内承诺；时间等新鲜量只出现在每个输入批次的消息里。

## 7. runs/（xllm run 目录）

```text
runs/<run_id>/run.json            xllm RunRecord（version 7）
runs/<run_id>/snapshots/NNNN.json LLMContextSnapshot（snapshot_version 6；先 fsync 再发布）
runs/<run_id>/.lock               run 执行锁（长期持有的 flock）
runs/<run_id>/exec/<call_id>/     shell 命令的执行目录：command、stdout、stderr、exit（命令结束时写）
```

`run_id` = `YYYYMMDD-HHMMSS-<6hex>`。宿主装配的 run 在 RunRecord 中增加（均可缺省）：

| 字段 | 含义 |
|---|---|
| `host` | `{assembled_by:"libopendan", session_id, runtime_kind, runtime_id, env_check}`；xllm 按保存的实际 runtime/target/cwd 接手，核验 Session PATH、环境、bin manifest/helper 内容；凭据只保存环境引用 |
| `host_commit_pending` | 宿主输入提交门槛（批次号）。非空时任何执行者都不得推理或调用工具，xllm 拒绝接手 |
| `host.extra.finish` | 宿主的结束决定：与终态 `status` 在**同一次** run.json 写入中记录（`{kind: done|wait|process_done|budget|error|stopped, finished, outcome, waiting, answer, error, usage, turn_end}`；`turn_end` 为本次结束关闭 Turn 的状态，空表示 Turn 继续）。结束流程中途崩溃时，恢复按它重做，而不是重新推断 |
| `host.extra.kept` | 保活决定（§4）：与快照、`status = paused` 在**同一次** run.json 写入中记录（形状同 `finish`，`kind = wait`、`waiting = true`，`wait_tasks` / `wait_children` 是等待的 task / 子 Session）。state 尚未进入等待时崩溃，恢复按它重做保活的提交，不重新推理；下一个输入批次发布检查点时清除 |
| `handover` | run 停在 behavior 交接点：`{next_behavior, at_ms}`，与让出时的快照、`status = paused` 在**同一次** run.json 写入中记录。非空时任何执行者都不得在该 run 上继续推理：xllm 遇到宿主 run 的 `Done{next_behavior=B}` 只记录它（不记 `completed`），`xllm --resume` 拒绝接手；由会话读取 B 的进入模式并提交转移。会话重新打开该 run 执行（status 回到 `running`）时清除 |
| `usage.llm_requests` | 本 run 的推理尝试数：libopendan 在每个 outcome 后加上本段经 run 的 `LlmClient::infer` 发起的 Round 数（含失败 / 中断），xllm 接手后在其上继续累加；任何执行者都不重置或覆盖 |

快照 `state.host["libopendan"]`（HostMeta）：`{session_id, base_input_len, process_entry, inherited_below, input_receipts[], history_epoch?, epoch_turn?, epoch_input_seq?}`，各执行者必须原样保留。`history_epoch` 三项在第一次中途重写后出现（为 0 时省略）：`history_epoch` 是本 run 已发生的中途重写次数，`epoch_turn` 是当前 epoch 开始时所在的 Turn（新 epoch 中先于任何 receipt 的条目归属于它），`input_seq ≤ epoch_input_seq` 的 receipt 属于更早的 epoch（身份仍有效，位置不再适用）。背景行只出现在输入消息里，显示记录是 `state.background_shown`，随 receipt 提交（[Session Input Protocol](<Session Input Protocol.md>) §6.6、§7）。

run.json `host.extra` 中由宿主冻结、恢复与重建工具时沿用的键：`call_intent: true`（该 run 的 behavior 声明 `[capabilities] call_intent`：每个原生函数的 schema 带 required 的 `intent`，执行前校验，交给工具前去掉，in-flight 记录与快照保留原始参数）。

**run 生命周期**：

```text
建立：   create run dir + 持 run 锁 → run.json（status running，无快照）
输入批次：注入消息 + receipt → ① 快照 fsync → ② run.json(latest_snapshot_idx, host_commit_pending=seq)
         → ③ state.json（live_run.turns、open_turn / turn_seq、消费位置、订阅游标）→ ④ 清 host_commit_pending
         → ⑤ 确认输入源（④ 之前不允许推理 / 工具；参考实现的故障注入点
         input_batch:after_input_checkpoint / after_state_commit / after_gate_clear 分别在 ②③④ 之后）
进行中： 检查点（CheckpointHook）：每个工具调用 / action 派发之前（该调用仍在待派发位置），
         以及推理之前（function call：每次推理前，即一批工具结果之后；behavior：只在 Step 边界，
         不在 Step 内层推理前）；快照 fsync → run.json 发布指针。派发前的检查点是“正在派发什么”
         的唯一记录，run.json 不另记在途调用
保活：   ① 快照 + run.json（status paused 与 host.extra.kept 同一次写入）→ ② 追加该 run 已产生的
         历史与 outcome(wait) → ③ state.json（run_state = waiting、wait_children、watched_tasks；
         live_run 与 open_turn 不变）。之后的输入批次照常注入同一个 run
结束：   ① 结果快照 + run.json（终态 status 与 host.extra.finish 同一次写入）
         → ② 生成 worklog 条目追加（fsync；关闭 Turn 时末尾为 turn_ended）→ ③ state.json（live_run=null、
         last_run=本 run；关闭 Turn 时 open_turn=null 并更新 turns_completed；子 context 结束时
         同一次提交里调用方的 run 重新成为 live_run；function call 循环里工具触发的子 context 返回时，
         ② 之前先把结果写进调用方快照替换占位结果（检查点，幂等），② 追加同一调用的 action_result，
         ③ 设 resume_run 而不是 internal_continuation）→ ④ 删除不再被引用的旧 run（持其锁、确认无未核对执行）
交接：   （§8）① 快照 + run.json（status paused，同时写 handover：next_behavior 的目标，或本 run 的
         调用登记的子 context（host.extra.sub_call））→ ② 追加该 run 已产生的历史与 outcome(suspended)
         → ③ state.json（run 入 process_stack、目标成为当前 behavior、internal_continuation）。③ 是
         提交点：之前崩溃，恢复时由 handover 记录（及 sub_call）重做同一次转移，不重新推理；之后 run
         不再是 live_run，不会重复进入目标。终态 status 只表示 run 已结束。
重写：   （上下文上限，见下）① 追加本 run 未写入的历史 + outcome(context_rewritten) 并提交 flush 标记
         → ② 重建会话历史，超预算时压缩（summary.json）→ ③ 以 system + 会话历史重建的上下文发布快照（history_epoch + 1）
```

**上下文上限中途重写**（llm_context X7）：run 以 `ContextLimitReached` 让出时，runner 不在快照里重写历史，而是把它交还 session 历史：

1. 用 flush 标记写入本 run 已产生而未写入的历史，末尾追加 `outcome(kind=context_rewritten)`，与 flush 标记同一次提交 state.json（没有新历史时两者都不写，重做不会重复）。
2. 按 §6 重建 session 历史，预算为 `history_budget >> (第几次 − 1)`：`history_budget = max(⌈窗口 × context_target_ratio⌉ − system 前缀, history_budget_tokens)`（窗口取快照 `request.budget.context_window_tokens`，`context_target_ratio` 取 `prompt.context_target_ratio`，缺省 0.30；system 前缀 = 输入开头的 system 消息与工具 schema，用 llm_context 的估算器；窗口未知时就是 `history_budget_tokens`）；provider 拒绝（`provider_refused`）时预算不超过被拒历史的一半。装不下就由 `llm_compress` 压缩（写 summary.json 与 `compaction` 条目），压缩后的历史落在预算以内并尽量填满。日志 `opendan.context.compaction.triggered` 带 `window_tokens` / `target_tokens` / `prefix_tokens`，`opendan.context.rewrite.completed` 带 `history_tokens_after` / `summarized` / `summary_tokens`；run.json `compactions` 加 1。
3. 以 `system + 历史消息` 作为新的输入恢复上下文（function call：`RewrittenHistory`；behavior：`RewrittenSteps`，step 全部折叠进输入，编号继续），HostMeta 进入新的 epoch，先发布快照（run.json `status=running`）再继续推理。

窗口与触发线：新 run 的 `llm_context.context_window` 显式值优先，否则宿主按 run 的模型别名查 AICC 路由选中模型的 `capabilities.max_context_tokens`（按别名缓存 10 分钟，查不到只记 warn），再否则 runner 缺省 128k；宿主可以用 `RunnerOptions.max_context_window` 给查到的值与缺省值设上限（缺省不设：窗口跟随模型；显式值不受限）。xllm 据此设 `context_window_tokens` 与触发线（`context_yield_ratio`，缺省 0.80；1.05M 的模型约 84 万）。窗口在 run 中途不变。

连续最多 3 次（两次重写之间有一次推理成功就重新计数）；仍装不下时 run 以 `paused` + `last_error.kind=context_limit` 保留挂起快照，下一次推进先重写再继续。多 Turn 的 Work（`policy.waits_idle` 的除外）这时结束：run `limit_reached`，Turn `failed`，Session `finished + failed`，`last_error.kind=context_limit`，report.md 带最后一次进度（`latest_report`，没有就取最后一次关闭 Turn 的回复）；它是 Todo 的 attempt 时，attempt 的报告引用指向这份进度报告。① 之后、③ 之前崩溃：恢复用旧 epoch 最后发布的快照，再次让出、重写，已写入的部分由 flush 标记跳过；③ 之后崩溃：新 epoch 的计数从 0 开始。receipt 的 `input_seq`、消费位置与打开的 Turn 都不随重写改变。

**run 的预算**（失控保护，不是工作配额）：

- `max_tool_iterations` 计工具批次；多 Turn Work 每个新 Turn 补满（同时清零 `wrap_up_rounds_used` 与告警标记）。剩余 ≤ 20% 时 checkpoint hook 在下一次推理前注入一行 `<<budget>>` 提示（每次补满一次，标记 `HostMeta.budget_warned` 随快照提交；flush 不把它写进 worklog）；用完时再注入一行，说明只剩收尾工具、不接受进度 report（每次补满一次，标记 `HostMeta.budget_used_up_told`）。用完后 explicit report 的 function call run 只剩收尾工具（`ToolPolicy.wrap_up_tools`，缺省 `report` / `ask_user` 中 run 以函数提供的；behavior `[budget] wrap_up_tools` 可改），不计次、最多 2 个批次；收尾批次里 `report` 不带 `is_end: true` 被拒（宿主由 `ToolCallCtx.wrap_up` 得知），仍占一个批次；其它工具 → `BudgetExhausted{ToolIterations}` → `budget_exhausted` 失败。
- 墙钟（`max_wallclock_ms`，来自 `.llm_context` 的 `timeout` 或 behavior `[budget] max_wallclock_ms`）只量一段连续运行：宿主每次从快照恢复 run（`resume_live_run`，含崩溃恢复与新 Turn）以及 run 在内存中等过输入后，都把 `state.started_at_ms` 置为现在；同一段内的批次续跑不重置。工具 deadline 同样由它推导。多 Turn Work 的会话缺省没有寿命上限；`policy.max_life_secs` 给了上限的（Jarvis 的 `plan_simple` 48 小时），到点后 checkpoint hook 在下一次推理前停住 run，转入同一种收尾：`control_applied{budget_wrap_up, which: lifetime}`，迭代数置 0，只剩收尾工具。没有打开的 Turn 时，timer 立刻给一次 tick 打开它的最后一个 Turn。收尾里的普通回复纠正一次，再来就以 `missing_end_report` 失败；结束报告不因还有 task 在跑被拒。
- `max_total_tokens` 按整个 run 累计，不按 Turn 重置，是可选的会话级成本上限（Jarvis 不设）。
- 可重试错误的退避与上限（宿主层，与 llm_context 的 `error_policy.max_consecutive_errors` 是两回事：后者管 run 内部连续错误，前者管 run 以可重试错误停下之后宿主隔多久、重试几次）：run 段以可重试错误（Timeout / Cancelled、Provider `Transient`、Runtime 来源）结束时 run 保留 `paused`、Turn 不关，同一次提交写 `state.retry`：连续第 n 次排重试，`not_before_ms = now + min(base × 2^(n−1), cap)`（runner 缺省 base 30 s、cap 10 min），登记表 `status.retry_not_before_ms` 是它的投影。退避期内 drive 不推理、不取输入（控制照常处理），返回 `Error`（`last_error` 带 `retry_not_before_ms`）；输入里有用户消息时越过退避立即重试（消息进入同一批次），错误之后 run 已收下的批次（用户消息的那一批，含它提交后崩溃的情况）同样立即重试；定时器、task 结束、子 Session 回报等自动输入等到退避结束。已重试 `max_retry_attempts` 次（缺省 6，累计退避约 25.5 分钟）或距第一次超过 `max_retry_duration`（缺省 30 分钟）后再遇到可重试错误，按不可恢复处理：Turn `failed`（`finish_failed` 的 Session 随之结束），`last_error = {kind: "provider_unavailable", retries_exhausted: true, attempts, since_ms, at_ms, message: 最后一次错误}`；Todo 观察据此给出 `provider_unavailable: … gave up after N retries over M min`。计数只累计连续的可重试错误：本段有过成功推理、或任何其它 outcome（Done、保活、交接、上下文上限、中断、Turn 结束、不可恢复失败）都清空 `retry`。它随 state 持久化，宿主重启不清零，停机时间计入 `since_ms`；退避不计入墙钟（恢复 run 时重置 `started_at_ms`）。宿主不读 provider 给的重试间隔。日志 `opendan.run.retry_scheduled` / `opendan.run.retries_exhausted`。
- 顶层 run 出 `BudgetExhausted{Wallclock | Tokens}` 时先进收尾（每个 Turn 一次，`HostMeta.budget_wrap_up_turn`）：flush 本 run 历史并写 `control_applied{budget_wrap_up}`（detail 带 `which`），快照 `started_at_ms = now`、`tool_iterations_left = 0`、`wrap_up_rounds_used = 0`（`Tokens` 再把 `max_total_tokens` 抬到当前用量 + 2 次收尾推理的估算），注入一行 `<<budget>>` 要求立即结束，发布快照后继续；收尾里 `report` 成功即按真实结局结束，收尾后再触顶照旧失败。子 context 不收尾，失败返回调用方。`ToolIterations` 不走这条（它已有收尾工具）。

**保留**：`live_run`、`last_run`、`process_stack[].run_id` 引用的 run 保留；其它 run 在确认没有未核对执行后删除；旧快照按需裁剪（保留最新几份与已发布指针）。
- `host.extra.tasks`（宿主字段）：run 的工具结果里引用过、LLM 还没有看到其结束的后台 task id（含子 Session 的 `session:<sid>`）。结果首次引用一个 task（且不是一条已结束命令的结果）或说明它“still running”时加入；之后关于它的其它结果（它的结束）移除。它是“本 run 启动的工作”：保活时据此判断还在运行的 task 与子 Session（§4）；run 结束而 Session 未 finished 时，这些 id 与当时 resolver 报告仍在运行的 task 一起记入 `state.watched_tasks`；run 的结束在崩溃后被重做时同样从这里取，不依赖见过这个 run 的进程。
- `host.extra.task_calls`（宿主字段）：task id → 交出它的那次调用的 `call_id`。task 结果输入的 `call_id` 属性取自这里（Session Input Protocol §9）。
- `host.extra.sub_call`（宿主字段）：本 run 的 `call_behavior` 或具名函数调用登记的子 context（`ChildCall`，`trigger = tool{call_id, task_id: "subctx:<call_id>"}`）。一个 run 只能登记一个；run 段结束时会话据此交接（§8），交接提交后清除。

## 7.1 显式报告与完成提交（版本 6）

Session 的 function_call 默认启用工具列表含宿主 `report`；自定义工具列表可显式选择 `{name:"report"}`。`explicit_report` 策略会把它加入该 run 的冻结工具配置；显式 `tools.enabled=false` 与 function_call 的显式完成策略冲突，准备时拒绝。参数为 `{report: string, artifacts?: string[], result?: JSON, is_end?: boolean, outcome?: "succeeded" | "failed" | "blocked"}`：`report` 必须非空，`is_end` 缺省 false；未知参数拒绝。普通报告更新当前 run 的报告和顶层 `state.latest_report`，不关闭 Turn、不发送消息、不截断工具批次。独立 xllm 不默认提供此工具；接手已有宿主 run 时只能保留冻结的描述，调用返回需要 Session 执行器的工具错误，不自行接受报告。

采用 `completion=explicit_report` 的顶层 Work 提交最终报告时必须填写 `outcome`。工具调用把它与 `is_end: true` 放在同一层，XML 写作 `<report end="true" outcome="succeeded">…</report>`。验收通过用 `succeeded`，执行或验收失败用 `failed`，缺少必要输入、权限或其他前置条件用 `blocked`。三者都结束本次 Work。后两种均将 Session 及 Turn 记为 `failed`，并保留报告和产物。宿主拒绝缺少 `outcome` 的新提交。恢复已接受且缺少该字段的旧报告时沿用成功语义。只有顶层 Work 的最终报告可以携带此字段。Goal 的决策、其他应用的结构化数据仍放在 `result`。

XML 的 `<report end="true">` 与工具 `is_end=true` 使用相同的宿主校验、报告归属及最终交付。`end` 缺省或 false 为阶段报告；true 与任何本次动作（XML actions、provider-native tool_calls）或非空 next_behavior 互斥。空 actions 允许；非法布尔值、重复 report、空结束报告，以及 END/done 终止指令均拒绝，副作用前反馈可修正错误。没有 report、动作与调度的 Step 是 Yield（§4），不是错误。同层可带 `<artifacts>["out.txt"]</artifacts>` 和 `<result>{"ok":true}</result>`，须同次有 report；正文保持自由文本。

产物是显式选择的工作目录相对文件路径、桶对象（`obj://bucket/<bucket_id>/<key>`，如媒体命令返回的结果）或对象 id（如 `cyfile:…`），不从正文或目录扫描推断。不含路径分隔符和空白、能解析为 ObjId 的项按对象 id 处理，原样登记，不读文件；桶对象交给对象库保留（`ObjectStore::retain_url`：OpenDAN 把别处的绑定 `bucket.copy` 进本 Agent 的 `artifacts` 桶），记录它的 obj_id 与保留它的 url。文件项拒绝绝对路径、上级路径、runtime URI（如 `host:/…`）、目录及逃逸工作目录的符号链接；跨 Session 转交使用已提交的 obj_id，不能转交另一个 Session 的相对路径或节点路径。宿主保存 `.opendan_agent_session/reports/<submission_id>/<index>-<sha256>` 稳定副本，源文件随后变化不改变交付。宿主提供对象库（`RunnerDeps.objects`）时，接受报告时把稳定副本放入对象库，对象名取产物文件名；对象库返回保留它的桶绑定（`StoredObject.url`）时稳定副本随即删除。记录为 `{path, reference?, digest?, obj_id?, url?}`：文件项有 reference / digest，放入成功或本来就是对象 id 时有 obj_id（规范的 `type:hex` 形式），被桶保留时有 url（`obj://bucket/...`）。对象库上传或绑定失败时拒绝该次报告并返回可纠正错误，不接受无附件的成功交付；未提供对象库的独立运行环境仍可保留稳定文件。JSON result 不固定业务 schema，显式 null 也保留。

`ReportSubmission` 的 schema 为 `report_submission.schema.json`：`{id, run_id, source, report, artifacts, result?, is_end, outcome?, accepted_at_ms}`。source 是 `{kind:"tool", call_id}` 或 `{kind:"behavior", step_index}`；id 由 run 和 source 确定。`run.json.host.extra.reports` 保存已接受提交，结束意图独立于普通阶段报告。重复同源同参数返回已保存回执；同源变参拒绝。工具结果仅给出 accepted、report_id 和 is_end，不重复报告正文。

接受结束前检查停止状态、当前 run 的后台任务，以及顶层 Session 跟踪的 task / 尚未收齐结果的子 Session；未满足则拒绝并允许模型修正。子 context 完成只返回调用方，`process_result.submission` 携带原报告、产物和可选 result，不写父 Session 的 final_report。执行成功后 Work 的 acceptance 仍为 pending，人工验收由 decide 独立决定。

提交顺序：工具派发前发布完整待执行批次快照 → 校验并持久化报告与稳定产物 → 返回工具回执 → 平滑让出并为余下每个调用记录未执行/Cancelled → 发布配对快照 → 保存终态 finish 决策 → worklog、report.md 与 state 提交。接受前已执行工具不回滚；拒绝报告不截断批次。XML 结束本身不能带动作，先发布结束 Step 快照再提交报告。已经接受的结束先于后到的 Stop 完成；先被宿主观察到的 Stop 拒绝新的结束提交。

顶层最终交付是 `worklog.report_delivery{run_id,turn,submission,assistant}`：assistant 由报告正文与产物链接机械生成，不是模型 Round；链接形如 `[文件名](obj_id)`，没有 obj_id 时指向稳定副本。报告文件和 Session result 使用同一文本。出站消息的正文只有报告正文，有 obj_id 的产物作为 `RefItem::DataObj` 附件随消息发出（label 为文件或桶对象产物的名字，或对象库查到的对象名；有 url 时作为 `uri_hint`）；没有 obj_id 的产物在正文末尾注明未附上。原 assistant/工具回执仍用于审计；重建模型历史时只渲染一份最终交付，隐藏来源 XML Step 的重复正文、将原工具参数替换为交付引用，不重新执行 report。阶段报告不生成该消息。finished Session 拒绝新输入，终态 Work 的修改创建新 Work。

恢复读取同一报告 journal：报告已持久但尚无回执时，恢复原待执行批次，仅回填该提交的已保存回执；配对快照已持久但尚无终态时，直接平滑完成；终态与 worklog 提交之间崩溃时，截断未提交尾部并重做同一 finish。全过程不新增推理、不重复登记产物/交付/关闭 Turn。xllm 拒绝继续已接受结束意图的宿主 run，交回 Session；hosted XML 最终快照由 xllm 以 paused 交回 Session：宿主校验成功则从同一结束 Step 提交和交付，校验失败则回到同一 context 反馈纠错；独立 xllm 的有效结束仍为 completed。

## 8. behavior process 与 run

同一时刻只推进一个 run。模型用 `next_behavior = B`（behavior Step）或 `call_behavior({behavior: B, task})`（工具 / action）指定目标，会话读取 **B 的进入模式**（§4.2 `extensions.opendan.behaviors`）决定如何调度：

| 进入模式 | 当前 run | 目标 run |
|---|---|---|
| `switch_context` | 挂起为 `parked` 帧 | B 有 `parked` 的 run 就恢复它（它自己的 system、工具、历史、编号与剩余预算）；否则按 B 的配置新建：B 自己的 system / 工具 / 模型，历史只按 `inherit` 装配，不带入其它 context 的快照。B 的 `<report end="true">` 请求完成当前 context，不会自动回到上一个 behavior |
| `create_sub_context` | 挂起为 `caller` 帧 | 每次新建子 run：B 自己的 system 与配置 + 任务输入，父历史按 `inherit` 显式选择（`llm_context::derive_child`）；结束后结果交回调用方 |
| `fork` | 挂起为 `caller` 帧 | 每次新建子 run：调用方的配置、system 与分叉点的完整有效历史（`llm_context::fork_snapshot`），再追加任务输入；结束后结果交回调用方 |

没有“同一个 run 换 behavior / system”的切换。`switch_context` 只能由 `next_behavior` 触发；两种子 context 可以由 `next_behavior` 或 `call_behavior` 触发：

| 触发 | 调用方的停止点 | 子结果返回 |
|---|---|---|
| `next_behavior = B` | 完整 Step 的 `Done` | `process_result` 渲染进调用方的下一个 `on_context_switch` 输入批次（`<process_result behavior status>`） |
| `call_behavior`，或目标 `[tool]` 声明的具名函数 | 调用立即返回占位结果（“子 context 运行这次调用”），run.json 记 `host.extra.sub_call`（task id `subctx:<call_id>`；一个 run 只能登记一个）；同批其余调用照常派发，这批都有结果后、下一次推理之前，检查点钩子中断本段（`a sub context was called`），会话随即交接，调用方不再推理 | function call 循环：返回的提交把结果写进调用方快照，替换这次调用的占位结果（正文是 `submission` 或输出，后面跟 `<clarifications>` 这类问答；`failed` 时是错误结果，`needs_user_input` 时第一行写明 status），worklog 追加同一调用的 `action_result`，`resume_run = true`，调用方 run 不带交接批次接着推理；替换不了时（这批之后已有别的消息）退回交接批次。behavior 循环：同上一行，`process_result` 带上发起它的调用（`<process_result behavior status call_id>`）。`status` 为 `ok / failed / needs_user_input`，以 `report` 结束时正文是 `submission`（报告、产物与可选 result） |

子 context 的规则：

- 子 run 写入 `runs/`，进入时的交接批次（`on_context_switch`）带 `<sub_task mode="…">任务</sub_task>`（具名函数的任务是其 `task` 模板的渲染结果；Goal Session 里附“不要问用户”，其它 Session 附“只在一个回答决定其余时用 `ask_user` 提问，回答以 `<<task_result>>` 回来”）；fork 目标冻结的 `[budget]` 限制子 run；它继承的部分不由它写入 worklog（function call：`request.input` 即继承的前缀；behavior：`HostMeta.inherited_below` 之下的 step），step / action 编号接着调用方的，调用方恢复时编号不小于子 run 的，保证 `(run_id, step_index)` 与 `call_id` 唯一。预算、用量、错误计数与输入 receipt 独立；调用方恢复时不重置自己的预算。
- fork 的分叉点：交接总在调用方没有未完成的批次 / Step 时（`next_behavior` 在 run 段结束之后，工具触发在这批调用之后的推理边界），分叉点就是它此时的全部历史，包括触发它的调用与占位结果；占位结果只有分支看得到，后面跟交接批次。
- 子 context 无论以什么结束都返回调用方，**在子 run 结束的同一次提交里**出栈、调用方的 run 成为 `live_run`、写入 `process_result`：`END` / 交付结果 → `ok`；`WAIT_USER_MSG` → `needs_user_input`（子 context 不消费调用方的输入队列，由调用方去问用户）；不可重试错误、预算耗尽、交接到没有进入模式的 behavior → `failed`（不结束 Turn）；交接到 `switch_context` 目标也只是返回。子 context 可以再调用子 context，`caller` 帧最多 4 层，超出时调用失败。
- 子 run 新增的记录进入 worklog 供审计，但不进入调用方的上下文：为其它 context 重建会话历史（§6）时，已返回的子 run（有 `process_done` outcome）只渲染这条 outcome（即交回的结果），不渲染它的过程；工具触发的子 run（outcome 带 `call_id`）连这条也不渲染，结果在调用的工具结果里。压缩时同样过滤，但压缩只识别被压缩片段内的 `process_done`：切点把子 run 的记录与它的 `process_done` 分开时，切点之前的那部分仍会进入摘要（当前实现的限制）。

交接都发生在同一 Turn 内：交接批次（`input_batch`，receipt `opens_turn = false`）加入打开的 Turn，子 context 结束（`process_done`）也不关闭它。

挂起时先写入该 run 已产生而未写入的历史（`flushed_message_count` 或 `flushed_step_index`，以及 `flushed_input_seq` 前移），worklog 因此保持时间顺序。

**flush 标记**（`live_run` / `process_stack[]` 中）：function call run 以位置计数（`flushed_message_count` = prefix 之后已写入的消息数，只在 `flushed_epoch == HostMeta.history_epoch` 时有效；快照的 epoch 更新时从 0 计，且只用 `input_seq > epoch_input_seq` 的 receipt 定位消息）；behavior run 以身份计：`step_index < flushed_step_index` 的 step（身份高水位，不是数量：子 run 继承的 step 不由它写入）与 `input_seq ≤ flushed_input_seq` 的注入消息已写入，不受中途重写影响。只有已完成的 Step（`steps` / `last_step`）会写入 step 条目，仍在派发 action 的 `action_step` 完成后才写该条目。Behavior 的 `StepRecord.native_messages` 保存本 Step 内层原生调用和回执，排除最终 assistant；它们先于所属 step 条目投影为 assistant_message / action_result，不额外推理或增加 Round。未完成 action_step 的 native_messages、以及 accumulated 中 request.input 之后的内层尾部也可先写入。Behavior 模式的 `flushed_message_count` 表示该未完成 Step 已写入的原生消息前缀；之后转存为完整 Step 时消费这个前缀并重置，避免重复写调用和回执。已继承的 Step 连同 native_messages 一起跳过，子 run 不重复登记父过程。注入消息按 receipt 的位置排序：`request_input` 位于 `after_step` 之前，`step` 位于所附 step 之后。

## 9. binding.json 与 .runtime/bin

```jsonc
{ "schema": "opendan.binding/6", "runtime_id": "rt-…", "connector": "native | node_executor", "target": {"host":"host:…", "uid":"1000"}, "workdir": "/abs", "workspace": null, "bound_at_ms": 0, "bound_by": "rn-…" }
```

- `runtime.frozen`（2026-11-04 起为**工作 runtime**，[runtime 工作模型 TODO](../../../notepads/opendan-agent-runtime-lifecycle-todo.md) §0.3）：创建时由 `api::freeze_runtime` 一次解析并冻结的工作 runtime——`shell()` 在哪执行。UI / chat 类 Session 恒为私有 runtime（`selected_by: private`）；其它 Session 取显式 `--runtime`（`explicit`）> 继承父 Session（`inherited`）> 私有（`private`）；owner 的默认 runtime 不参与。冻结的是 `runtime_id`、`connector`（`native | node_executor | ssh`）、`revision`、`caps`（已知的平台；冻结手册时只用它按手册的 `platforms` 过滤，2026-12-10 之前还有声明的 `baseline`，旧配置里的读入后忽略）与 `grant`（这台 runtime 允许什么：`ops / roots / computer / expires_at_ms`），恢复与重试只用它。登记表条目的 `runtime_id` 是它的副本。`connector` 为 `node_executor` 的 Session 经 Node Executor 执行，binding 的 `workdir` 是节点上的目录（`C:\…` 等按目标 OS 书写，控制侧不 canonicalize），`target` 含 node_did / profile_id / store_id / workdir_roots / identity_mode。幂等重建比较 `runtime.runtime_id()`：同 idempotency key 换 runtime 是冲突。
- **两种 Session 形态**：工作 runtime 为私有的 Session 是多 runtime session——有 `agent-session`，可经 `agent-session run --runtime <id|workspace> [--cwd] [--timeout] -- <cmd>`（单条命令，`--` 后多个词是命令和它的参数，一个词是交给目标 shell 的命令行；走宿主的 `runtime_exec`，记录在 Session 的 `state/runtime_ops/<op_id>.json` 与 Agent 的 `state/runtime_ops/`）与 `agent-session copy` 访问任何已登记且可用的 runtime；工作 runtime 为其它 runtime 的 Session 是单机 session——只有 runtime 层工具（`shell / read / write …`），节点上**不安装** `agent-session` helper，不能访问别的 runtime，它要的材料由创建者事先放到位（或 workspace 就在那台机器上）。binding 不为此升版。

- 首次推进时用不覆盖发布写入（`link` / `renameat2(NOREPLACE)`），之后不变；runtime_id 不同必须拒绝（RuntimeMismatch），发生在任何推理之前。
- workdir：始终是工作 runtime 上的 Session 工作目录（私有为 SessionDir，节点为 `<账户 home>/.opendan/<agent>/sessions/<sid>`，账户 home 由执行器 `describe` 报告；不在授予的 roots 内时改用第一个 root 下的 `.opendan/<agent>`）；显式 Runtime workdir 必须与它一致，否则绑定失败。Workspace 不改变默认位置：`binding.workspace` 保存创建时固化的 `workspace_binding` 快照（其 `location.runtime_id` 即 Workspace 的 runtime，可与 session-runtime 不同），运行及恢复时核验稳定身份和位置修订，失效终态失败、不重绑。见 [Agent Workspace Protocol](<Agent Workspace Protocol.md>)。版本 4 的 binding（workdir 曾是 Workspace 目录）读取即阻塞，不迁移。
- 节点 Session 的工作目录里另有 `.opendan/session.json`（Session 上下文：agent、session、runtime、workdir、`state_url`、workspace 视图）与 `.opendan/session.token`（只对本 Agent 服务、本 Session 有效的 token，24 小时，每次绑定重写）：给节点上的标准工具（`buckyos`、AICC 命令）取服务身份用（`session.service_token`），单机 session 的 `report` 走 runner 的 report 工具，不依赖 helper；节点上恰好装着 `agent-session`（host 的 agent-tools 清单含它）时它仍能经 kRPC（`session.helper / session.task / session.token_refresh`）找 AgentService，但手册不引导单机 session 用它。见 [Agent State Protocol](<Agent State Protocol.md>)。
- `state/transfers/<transfer_id>.json`：`agent-session copy` 的记录（源 / 目的的 runtime 与实际路径、临时文件、大小、整文件 hash、`transferring | verifying | committed | failed | cancelled`、失败步骤）；同一调用的重试据此核验目标而不重复覆盖。断网或命令被杀留下的临时文件不删，同一 Session 再复制相同的源和目标时沿用这条记录，从临时文件的实际大小继续，最后校验整个文件，不一致就从头传一次；取消、校验不通过、源文件变了或目标已存在才删。旁边的 `<transfer_id>.lock` 由正在复制的进程持有。
- `state/runtime_operations/<operation_call_id>[-<n>].json`：`executor_call` 投递的操作记录（格式同 Run 目录里的 `runtime_operations/`），一组命令每条一份，投递前全部写好；`operation_call_id` 由 run_id 和 call_id 派生，整个 Session 内唯一，后面的 Run 据此查询和取消。没有 Session 的宿主写在 Run 目录。
- binding.json 核验打开后的 runtime_id、connector、target、workdir，不只比较声明的 connector；每次推进都要幂等修复并核验环境：`.runtime/bin` 按期望集合（tool_plan 墓碑 + `agent-session` 包装脚本）重写，`.manifest.json`（条目 → sha256）最后写入；核验失败（缺文件、内容不符、不可执行）不得推理，下次推进修复。
- 墓碑：`#!/bin/sh` 输出 `{"blocked_by":"tool_plan",...}` 与人读说明到 stderr，`exit 127`。
- **runtime 属于 Session**：同一 Session 的全部 Turn、behavior、子 context、fork 与恢复使用同一个 runtime 与绑定；子 Session 继承父冻结的 runtime 与配置，首次推进时自己绑定。创建 Session 不绑定。

共享 Runtime 来自 agent_tool::runtime，执行实现不再保留在 Session 层；Session 仅装配 bin/helper 与通用环境。prompt.llm_context.runtime 是构造配置，runtime.requirement 是绑定要求；推理、工具及旧执行恢复前先核验 binding。control workdir（run.json.workdir）与执行 cwd（config.runtime.workdir）分开保存。Session helper 未部署到远端时 remote_ssh 报 Capability，不把本地 bin 路径放进远端 PATH。节点 runtime（`node_executor`）的 Session 不把控制侧的 bin、cmd_skill 命令目录与 AgentRoot `tools/` 放进节点 PATH，命令只来自节点自身的 PATH；`agent-session` 只属于私有 runtime 的 Session，节点上不安装 helper（[Session Runtime TODO](../../../notepads/opendan-primary-runtime-tools-todo.md) §6.1 的那条欠账改为不做）；报告中列出的节点文件通过冻结的 Node Executor 分段读取到控制侧稳定副本，再上传对象库取得 obj_id；核验绑定的节点、profile、store 和执行身份，按节点的路径规则拒绝越出会话工作目录的符号链接，每段核对规范路径、整文件长度、分段长度和内容摘要。分段遵守 executor 的 max_file_bytes，不能截断大文件后作为成功产物提交。现有读取协议不提供跨分段文件快照，产物提交期间不得继续改写源文件。

## 10. 恢复顺序（drive 开头）

0. 宿主重启后的第一次驱动（只对宿主这次启动之前就存在的 Session，由宿主的 Supervisor 在它的第一次登记表扫描期间发起）：取到 session 锁、读到已提交的 `state.json` 之后，先判定这个 Session 重启前是不是正在工作（判定规则见 Session Control Protocol §8）。是的话写 `state.paused`（`source = interrupted`）与 `control_applied{command: pause, input.src: "_runner"}`，本次驱动到此为止：下面的恢复步骤照常在以后的驱动里做，但暂停期间不推理，从检查点继续要等 `resume`。`xagent` 直接驱动的 Session 没有这一步。
1. 取 session 锁（身份必须等于 `session.driver.principal`）；校验 schema 主版本（`state.json` 必须是 `/6`、`session_config.json` 必须是 `/7`，否则 RecoveryBlocked；不迁移，也不按旧字段读取）。
2. 登记表 `location` 必须等于本目录，否则不推进。
3. 截掉 worklog 未提交尾部（文件短于 `committed_bytes` → RecoveryBlocked）。
4. 打开 runtime 并核验完整 binding 与 bin/helper 环境；删除未被引用的 run（持锁；记录不可读则保留）。命令留下的进程不归 run 管，不核对也不停止。
5. live_run：持 run 锁（拿不到 → RunBusy）；读 run.json 与已发布快照（缺失 / 损坏 / 版本不支持：run.json `version ≠ 7` 或快照 `snapshot_version ≠ 6` → RecoveryBlocked，保留现场）；校验快照 receipt（批次 1..n 连续，state 已应用的批次必须在快照中）并补交 `input_seq > applied` 的 receipt 到 state（只补元数据，按 `opens_turn` 打开或加入 Turn，不重新追加消息）；门槛非空且 state 已覆盖 → 清门槛；run 已到终态 → 按 `host.extra.finish` 重做结束（没有记录时——例如 xllm 跑完——从最终快照推断：behavior 取最后一个 step 的 next_behavior 与 report，function call 取最后一条 assistant 文本）。run 停在未提交的交接点（run.json `handover.at_ms ≠ live_run.handover_at_ms`；目标是 `host.extra.sub_call` 登记的子 context 时按工具触发的调用交接）→ 按 §8 提交这次转移，不在该 run 上推理。run 带 `host.extra.kept` 而 state 尚未进入等待 → 按记录重做保活的提交（§4），不重新推理。
6. 重试确认已提交的输入位置；补发登记表回报与感知。
7. Goal Session：载入 / 补发 `state.goal`（§4）：发布已提交而未写回 Goal 的 Goal State 与 Activation 记录。
8. 读取新输入、应用 control；finished 则拒绝剩余普通输入。
9. 恢复 live run，从最新检查点继续：没有结果的调用（批次里余下的、未完成 Step 的 action）重新派发。其中第一个可能已被上一个执行者开始，由 runtime 的工具管理器按 `call_id` 回答，从不盲目重放：shell 查 `local:shell:<call_id>` 任务（已结束就是它的结果），幂等工具重跑，其它返回“结果未知”（`unresolved`，附 runtime 按执行目录读到的情况）。保活中的 run 等它的输入；子 context 已返回（state 有 `process_result`）的调用方清除 `host.extra.sub_call`；挂起在上下文上限 → 先按 §7 重写再继续。

RecoveryBlocked 时只在 `state.last_error` 记录原因并回报，保留 live_run、run 目录、消费位置与执行证据，不自动放弃。
