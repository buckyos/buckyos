# Jarvis 提示词 Review 后续：上下文质量、UI 成本与 LLM 压缩（TODO）

日期：2026-11-29；2026-12-04 对照现有实现复查，加 §5

状态：**已实施，未提交**（2026-12-04，按 §6 的裁决；实施记录见 §8）。P0 四项已提交（`801d9902c`，§0）。未做：P2-1 的测量（要真实 Provider，§8.3）、§7 的真实模型样例与 DV、另起的两单（M4/Q13、C-1③/Q14）。

来源：2026-11-29 对 Windows DV（Zone `lzctest`，Agent `jarvis.lzctest.bns.did`）11-27～11-29 约 30 个 session 的 review。看的是每个 run 最后一个 snapshot（即最后一次推理的完整输入），以及 `logs/aicc`、`logs/opendan`，另外对照了 ui-20261123-1 压缩前后的两个 run。模型主要是 `gpt-6.1-sol`（work / explore）、`gpt-6-astra`（plan）和 `deepseek-v4.1-flash`（11-28 以前的 UI 与部分 work）。

范围：Jarvis 包的提示词（`apps/jarvis_agent/agent/`），libopendan 宿主怎样把历史、输入、子会话信息渲染给模型，UI 会话的成本，LLM 压缩，work 用哪个逻辑模型。AICC 只涉及 P2-1 的排查和 §5 依赖的用途表。

路径均相对 `buckyos/src/`，另注明的除外。§2–§4 的行号以 `38493ae8d` 为准；§1.1、§5 的行号以 `3eb185534`（12-04）为准。实施时请重新定位。

相关单：[提示词机械构造整改](./opendan-prompt-mechanics-todo.md)（C1 按位置降级、E4 `<process_result>`）、[窗口回到模型上限与压缩质量](./opendan-context-window-compaction-todo.md)（W1 窗口跟随模型）、[压缩失败卡死会话](./fixbug-jarvis-silent-after-compaction-failure.md)（B1 降级、B2 退避）、[Jarvis 默认聊天与会话路由](./jarvis-chat-route-todo.md)。

## 0. 已做：P0 四项（2026-11-29，已提交 `801d9902c`）

| 项 | 现象 | 改动 |
| --- | --- | --- |
| 任务结束被吞 | work-20261128-13（T05 第 1 次）：`site try` 21:10 已结束，但 `<<task_result>>` 一直没送达；21:13 runner 发 nudge 说 "Nothing you started is running"；模型照提示回一句话后被判 `missing_end_report` | `RunningTaskResolver::peek()` 只看状态、不算已读。宿主自己的查看改用它（`observe.rs` 后台输出、`outcome.rs` `keep_while_running`、`drive.rs` 停止流程、`reports.rs` final report 门槛）；`state()` / `wait()` / 模型的 `cancel_task` 照旧算已读 |
| 预算收尾信号太弱 | work-20261128-2：`<<budget>>` 只提示一次；用完后模型连续两次 `report(is_end:false, "继续。")`，最终 `budget_exhausted` | 用完时再注入一行，说明只剩收尾工具（`HostMeta.budget_used_up_told`）；收尾批次里不带 `is_end: true` 的 `report` 会被拒（`ToolCallCtx.wrap_up`） |
| Goal 的 report 带 `outcome` 被拒 | goal-20261127-3：`report(outcome: succeeded)` 被拒，随后 token 预算用尽，正式报告丢失 | `ReportTool::for_kind`：只有 Work 会话的 schema 有 `outcome` |
| 长 objective 拿不到记忆召回 | plan 派出的 Todo objective 超过 4096 字节，召回直接报错，17 次、7 个 session | `memory/recall.rs` `clip_query_text`：按字符边界截到 4096 字节 |

## 1. 复查方法（供核对本单的证据）

- 最后一次推理的输入：`C:\buckyos\data\home\lzctest\agents\jarvis.lzctest.bns.did\sessions\<sid>\.opendan_agent_session\runs\<run>\snapshots\<最大编号>.json` 的 `state.accumulated`。thinking 是加密的，看不到推理内容。
- 每步的 cache 命中：`logs/aicc/aicc.*.log` 的 `aicc.llm.output` 行带 `usage.cache_read_input_tokens`。用 `task_id` 与 `aicc.llm.input` 对应，`request.messages` 是发给 AICC 的完整消息。
- 压缩事件：`logs/opendan` 里的 `opendan.context.compaction.*`，以及 session worklog 中的 `compaction` 条目。

### 1.1 12-04 对照现有实现

11-29 以后 Jarvis 包和 libopendan 的提交（本地模型、Agent 浏览器、文档重构等）都没有碰到本单的项。逐项核对如下。（这是实施前的现状；实施后的改动见 §8。）

| 项 | 现状（`3eb185534`） | 对本单的影响 |
| --- | --- | --- |
| P1-1 | 未改。显示用的命令行来自 `with_command_metadata_from_line`（`frame/agent_tool/src/lib.rs:515`）的 bash 切分；标题仍是 `derive_default_title`（同文件 625 行）的"命令 => 状态"；`shorten` 在 `runner/history.rs:272` | 无 |
| P1-2 a–d | 未改。`todos.rs:149` 的 `objective` 和 `msgs[0]` 仍是同一份 `task_text`；`history.rs:758` 仍渲染 `[outcome …]` 加全文 | 无 |
| P1-3 | 未改。`chat_route.toml:20`、`groupchat_route.toml:22`、`analyze_intent.toml:147` 仍提到 `clarifications` | `groupchat_route` 也要一起改 |
| P1-4 | 未改。`role.md`、`self.md` 仍是包里的原文 | 无 |
| P1-5 | 未改。`create-worksession` 仍只收内联的 `--objective` / `--msg`（`xagent_cli.rs:1476`） | §5 的 `--model` 改同一处，一起做 |
| P1-6 | 未改。`runner/todos.rs:107` 仍按 `started_at_ms` 计时 | 无 |
| P1-7 | 未改。`api.rs:825` 仍逐条截 600 字，不过滤 | 无 |
| P1-8 | 未改 | 无 |
| P2-1 | 未改。xllm 不发 `prompt_cache_key`；AICC 的 OpenAI 兼容服务端仍拒收（`frame/aicc/src/protocol_server/openai.rs:114`）。出站方向只有 Chat Completions 方言和 OpenRouter Responses 认这个参数（`protocol/chat_completions_dialects.rs:294`、`derived_responses.rs:400`），OpenAI Responses 适配器不带 | 无 |
| P2-2 | 未改 | §5 的提示词改动和这里的 chat_route 边界放在同一批 |
| P2-3 | 未改。`HistoryLine::of_window`（`history.rs:329`）只在 `[session.ui]` 给了 `history_budget_tokens` 时才用它 | 无 |
| C-1 | 未改。**建议要修正**：调用方没法关掉推理。路由到的精确模型带 `reasoning-*` variant 时，AICC 用 variant 的设置覆盖调用方传的 `reasoning` / `reasoning_effort` / `thinking*`（`frame/aicc/src/call/mod.rs:449`）；OpenAI 兼容入口直接拒收 `reasoning_effort`（`protocol_server/openai.rs:110`）。`llm.summarize` 用哪个档位由用途表决定，本地模型还把它路由到 `:reasoning-thinking`（`design/aicc/local_models.md:261`），正是 C-1 的失败形态 | C-1 改为：① 摘要调用的 `max_tokens` 留足（推理上限加 2 倍目标长度）；② 正文为空且 `finish_reason == max_output_tokens` 时直接走 B1 降级，日志记 `finish_reason`、`reasoning_tokens`、`output_chars`；③ 默认逻辑树里 `llm.summarize` 优先不推理的档位，属于 AICC 元数据，另起一单（Q14） |
| C-2 | 未改 | 无 |
| C-3 | 未改。**现象的解释要修正**：正常路径给模型的本来就是 `<history_summary>` 正文加 `<keep_exact>` 列表（`frame/agent_tool/src/llm_compress.rs:466`，11-03 起），`memory_candidates` 不进提示词。看到整段 JSON，是 `parse_summary_output`（同文件 768 行）的回退：它只认整段回复就是一个 JSON 对象（或包在 ```` ```json ```` 里），前面多一句话或 JSON 被截断时，原文整段被当成 summary。还没用 11-23 的 aicc 日志（`aicc.51396.log` 那次成功压缩的输出）核实 | C-3 改为：从回复里取最外层的 JSON 对象；摘要调用用 json_schema；仍解析不出来就算失败走 B1，不把原文塞进历史。Q8 随之变成"`keep_exact` 是否去掉正文里已出现的条目" |
| C-4 | 未改 | 无 |

## 2. P1：上下文质量

### P1-1 降级后的历史标题丢反斜杠，也丢了结果

- **现象**：ui-20261117-2 的历史里，旧工具结果被缩成这样：

  ```
  shell Get-Content $env:OPENDAN_AGENT_ROOTcmd_skillsbrowserreferencesreading-site.md -Encoding UT...[TRUNCATED] => success
  [shortened; the full result: `agent-session read-session ui-20261117-2 --turn 6`]
  ```

  路径里的 `\` 全没了，结果只剩 "=> success" 或 "exit=0 in 680ms"。模型不知道当时看到了什么，要么回头重读，要么凭记忆猜。

- **原因**：
  - `frame/agent_tool/src/lib.rs:520` 的 `command_line_text()` 用 `tokenize_bash_command_line` 切分命令行。PowerShell 命令按 bash 规则切分，反斜杠被当作转义符吃掉了。
  - `frame/lib_opendan/src/runner/history.rs` 的 `shorten`（约 270–292 行）在 Title 级只用 `meta.title`，也就是"命令 => 状态"。

- **建议**：
  1. 显示用的命令行不经过 tokenizer：直接截取原始 `command` 的前 N 个字符。tokenize 只用于取 `cmd_name`。
  2. Title 级的形状改成 ``shell `<命令前 120 字>` — intent: <调用的 intent> → exit 0, <首个非空输出行>``。intent 是现成的、信息量最高的一句话；首行输出能保留关键事实，比如 `SDK_EXIT=0`、`{"ok":true,…}`。
  3. 回读命令（`--turn N`）保持不变。

- **验收**：
  - 单测：PowerShell 命令（含 `C:\…`、`$env:X\y`）渲染后反斜杠完整。
  - DV：新 UI run 的历史里，旧结果的标题带 intent 和首行输出。

### P1-2 同一内容在一次请求里出现多次

| 子项 | 现象 | 位置 | 建议 |
| --- | --- | --- | --- |
| a. Todo 的任务文本两份 | T05 的约 6 KB 任务文本，同时出现在 system 的 `## objective` 和第一条 user 消息里 | `frame/lib_opendan/src/todos.rs:149`：`objective` 与 `msgs[0]` 都是 `t.task_text()`；`runner/assembler.rs:360` 输出 `## objective` | 见 Q1。建议 system 保留全文（稳定，对缓存友好）；第一条消息只放 Todo id、标题和那段角色说明，并写明"任务全文见 ## objective"。Todo 更新照旧作为输入发全文 |
| b. analyze_intent 的结果两份 | UI 历史里，每次分析之后都紧跟两条 user 消息：`[outcome suspended → analyze_intent]` 加 `[outcome process_done] {…结果 JSON…}`，然后是 `<context_switch to="chat_route"/><process_result …>{同一份 JSON}`。每次约 2 KB | `runner/history.rs:758-780` 把 worklog 的 `Outcome` 渲染成 note | `process_done` 后面紧跟着同一 call_id 的 `process_result` 输入时，不渲染它的 report。`suspended → <behavior>` 这一行保留 |
| c. UI system prompt 两份规则 | reply-mode、`ctl perceive`、转发给工作会话这三条规则，在 chat_route 正文和 ui_core 手册里各写了一遍 | `apps/jarvis_agent/agent/behaviors/chat_route.toml:16,24,31`；`cmd_skills/ui_core/SKILL.md:20-30` | 规则留在 behavior 里，ui_core 只保留命令和参数，预计省约 2 KB。按 AGENTS.md 的 cmd_skills 联动表，同时核对 `groupchat_route` |
| d. 同一条 hint 在多个批次重复 | `item_reading-site-rednote-source@1` 在 ui-20261117-2 历史里出现了 4 次（第 166、267、282、325 条 background_context），`item_worksession-no-long-wait@1` 出现 2 次 | `runner/memory_batch.rs`（`shown` / `read_set`） | 先查清楚是 topic 的 tag 被再次提到导致重新召回，还是 `shown` 在 run 之间丢了。建议：hint 仍在本 session 当前窗口里就不再显示；被压缩掉以后最多给一行 "unchanged, shown earlier" |

### P1-3 `clarifications`：host 加的字段，模型会照抄

- **现象**：UI 会话里出现了 2 次 `unknown field clarifications (allowed: assumptions, evidence, …)`。
- **原因**：host 把 `clarifications` 塞进返回给模型的 `<process_result>` JSON 里（`behaviors/analyze_intent.toml:147,157-160` 的 `asks_field`），chat_route 又提到这个字段（`chat_route.toml:20`）。下一次进入 analyze_intent 时，模型照着历史里的样子把它写进了自己的回复。
- **建议**：host 附加的问答不放进结果 JSON，渲染成单独的 `<clarifications>` 元素（和提示词机械构造单的 E4 一起做）。备选：analyze_intent 的 schema 接受这个字段然后丢弃（治标）。

### P1-4 身份层没有按会话类型区分

- **现象**：
  - 所有会话的 `## Identity` 都是 `role.md` 加 `self.md`。
  - `role.md` 写的是 "You are an expert coding assistant … a coding agent harness"，又写 "the user's long-term companion intelligence"，两者矛盾；"a coding agent harness" 本身语法也不通。
  - `self.md` 的 "I still don't know much about my owner; I need to find a way to take the initiative and get him to talk more about himself" 出现在 T05 验收、plan、goal 里。这句用了性别代词，而且已经过时：记忆里已经有主人的姓名和账号显示名的 hint。
  - `self.md` 的文件时间仍是包里的原值，自我改进 Goal 从没更新过它。
- **位置**：`frame/lib_opendan/src/runner/assembler.rs:316`；`apps/jarvis_agent/agent/role.md`、`self.md`。
- **建议**：
  1. 重写 `role.md`：一句中性的身份描述，加通用约束（语言、证据优先）。去掉 "coding agent harness"；"编程专家"挪到 Work 的 behavior 或 `opendan_agent_dev` 手册里。
  2. `self.md` 只在 UI / group 会话装配（Q2），措辞去掉性别代词。
  3. 让自我改进 Goal 能在有依据时改写 `self.md`，或者明确它就是 owner 写的（Q2）。

### P1-5 Todo 与 Work 的 objective 写成了电报体

- **现象**：T05 的任务文本里有 `per-round100 NEW readable publication accounting against history100/current0`、`16batch/240reserved attempts,60000-byteFIFO`、`at most3 notes`。plan 收到的 owner 纠正里也有 `cumulative100`、`Keep3h`、`each3h max15,180s start cutoff`。下游会话得先自己解码；数字和单位粘在一起，容易读错。
- **原因**：
  - `behaviors/analyze_intent.toml:109` 示范的写法是把整段任务写进 shell 参数 `--objective "<…>" --msg "<…>"`。
  - `plan_simple.toml:68` 同样内联 `--content`。
  - 模型为了装进一条 PowerShell 命令而压缩措辞。代码里没有长度上限。
- **现状核对**：`todo add` 已经有 `--content-file` / `--content -`（`frame/lib_opendan/src/xagent_cli.rs:120`），但 `create-worksession` 只接受内联的 `--objective <t>` 和 `--msg <t>`（`xagent_cli.rs:101`）。`--msg-file` 只属于 `xagent run` / post（`xagent_cli.rs:44,600`）。
- **建议**：
  1. `create-worksession` 的 `--objective` / `--msg` 接受 `@<path>`，复用现成的 `file_or_inline`（`--event <json|@file>` 已经在用）。
  2. 提示词（analyze_intent、plan_simple、goal）要求用完整句子写；超过一段的内容先写成会话目录里的文件，再用 `@file` 或 `--content-file` 传入。
  3. `--objective` 只放一两句结果描述，细节都进 msg（Q3）。

### P1-6 plan 的 tick 把从没启动的子会话说成 "running"

- **现象**：
  - work-20261128-8 收到的 tick 写着 "T10 Restore immediate retry migration (attempt 1): running for 30m07s"。
  - 实际上子会话 work-20261128-17 一直是 `created / revision 0 / turn 0`，从 06:06 创建起就没执行过。
  - plan 白等了一个 30 分钟的 tick，最后是 owner 读日志后才介入。
- **位置**：`frame/lib_opendan/src/runner/todos.rs:111`。`running_lines` 只看 attempt 的 `started_at_ms`，不看子会话的注册表状态。
- **建议**：`running_lines` 读子会话的 `run_state` 和 `turns`。没有开始过 Turn 的写成 `created <since> ago, not started yet`；`paused` / `waiting` 照实写。子会话为什么没启动（06:37 发的 stop 也没被消费）是调度问题，另起一单。

### P1-7 给子会话的父对话摘录太脏

- **现象**：
  - work-20261127-2 第一条输入里的 "Excerpt of the parent session's recent dialogue"，包含 3 天前（11-24）的轮次。
  - 摘录里有一整条格式纠正消息（"Your reply does not meet the required format…"）和原样的回复 JSON。
  - UI 的 background_context 也被带了进来，其中有主人真实姓名和邮箱的 hint，跟子会话的任务（HN 阅读站）无关。
- **位置**：`frame/lib_opendan/src/api.rs:805` `dialogue_excerpt`：逆序取最近 N 条 user/assistant worklog，每条截 600 字，不做过滤。
- **建议**：
  - 跳过 host 的纠正消息、`<process_result>` 和 `[control]` / `[outcome]` note。
  - 去掉 `<<background_context>>` 块。
  - assistant 只取回复 JSON 里的 `reply` 字段。
  - 只取当前 topic 或最近 X 小时内的轮次（Q4）。

### P1-8 宿主状态行没把原因告诉模型

- **现象**：ui-20261117-2 历史里连续出现 4 次 `[outcome error]`，owner 发了 3 次 "继续"，但模型看不到为什么出错。实际原因是 OpenRouter 402 额度不足（`logs/opendan/opendan.26576.log:350`，`opendan.30108.log:120,131,254,297`）。
- **位置**：`runner/history.rs:772`。`Outcome { kind: "error", report: None }` 渲染成一个光秃秃的 `[outcome error]`。
- **建议**：带上 `last_error` 的 kind 和一行 message，例如 `[outcome error: provider 402 Payment Required — credits exhausted]`，让模型能如实告诉用户。`memory unavailable: …` 这类行也改成面向模型的说法：说明本次没有记忆可用，并告诉它照常继续。

## 3. P2：成本与行为

### P2-1 UI 会话的 prompt cache 命中率只有 5–13%

- **现象**：

  | 会话 | run | 输入 token | cache 命中 | 备注 |
  | --- | --- | --- | --- | --- |
  | ui-20261123-1 | 20261128-165402 | 3,788,386 | 10.9% | deepseek |
  | ui-20261123-1 | 20261129-011257 | 405,633 | 6.7% | gpt-6.1，输出 206 token，花费 $0.76 |
  | ui-20261117-2 | 20261129-093502 | 268,058 | 13.0% | gpt-6.1 |
  | work-20261128-11 等 | — | 2.4M–6.7M | 93–98% | 同样的模型 |

- **已验证**：
  - 同一个 UI run 的相邻两步（09:26:58 → 09:27:20），`aicc.llm.input` 的 messages 前 316 条完全相同（238 KB），但第二步 `cache_read` 只有 11,648 / 83,932。所以失效点不在 messages 前缀。
  - 非 messages 字段只有 `task_id`、`request_bytes` 和 `trace_id` 在变；`response_format` 会在 chat_route 与 analyze_intent 两套 schema 之间切换。
- **可疑点（未验证）**：
  1. AICC 发给 OpenAI 的请求里没有 `prompt_cache_key`（AICC 自己的 OpenAI 兼容服务端也拒绝它：`frame/aicc/src/protocol_server/openai.rs:114`）。所有 Jarvis 会话的前 256 token 相同，可能被路由到不同机器。
  2. `response_format: json_schema` 本身，或者它在同一个对话里来回切换，影响了 provider 侧的缓存。
  3. openai-responses 适配器在转换时丢掉或改写了较早消息的 reasoning item（`provider_state`）。
  4. 跨 run 时，上一个 run 的 `process_entry` 不同（中间经过 analyze_intent），chat history 就会从 worklog 重新渲染，而不是原样延续（`runner/history.rs:377-399`、`runner/live.rs:680-706`）。这一点只影响跨 run，解释不了同一 run 内的失效。
- **建议**（Q5：先测再改）：
  1. 在 AICC 的 provider 适配层，对出站请求按消息记录哈希，对比 UI 相邻两步，找出第一处不同。
  2. 用 `agent_tool.exe xllm` 重放同一请求两次，分别带和不带 `response_format`，对比 cached tokens（重放方法见 DV 记忆）。
  3. 按结果决定：在适配器里设 `prompt_cache_key = <session_id>`；或者把 UI 回复的 schema 从 `response_format` 改成只走 `submit_reply` 工具，让 schema 不再切换；或者修适配器。

### P2-2 UI 会话自己做重活，还 sleep 轮询

- **现象**：
  - ui-20261117-2 在主对话里直接写了 `extract.ts`、`render.mjs`、`source.json`，并跑了 `site try` 和 `site source put`。
  - `Start-Sleep` 等待：ui-20261123-1 共 12 次（40 / 100 / 180 秒），ui-20261117-2 共 7 次。
  - 中途遇到 402，主人催了 3 次。最后模型自己说"此前本 UI 多次停在检查阶段"，才交给工作会话。
- **原因**：
  - `chat_route.toml:20` 只说 "Answer what the conversation can answer yourself"，没有可操作的边界。
  - `cmd_skills/ui_core/SKILL.md:24` 把"小改动"划给 browser 手册，口径偏宽，换域名和改抓取程序都被算成了小改动。
  - work_simple 里有明确的"不要等待、不要轮询"规则，chat_route 里没有。
- **建议**：
  1. chat_route 写明边界：要写或改代码与程序包、要试跑超过一两轮、要等待长命令的事，一律交给 `try_analyze_user_intent`。
  2. 加一条：不要 `Start-Sleep` 或轮询，shell task 的结束会作为输入回来。先核对 `live.rs` 的 `UI_SHELL_NOTE` 里已经说了什么。
  3. ui_core 里"小改动"列举到可核对的程度：隐藏话题、暂停来源、改频率、整理一页。换域名、改 extract 不算。
  4. 可选的运行时防护：UI 会话的 shell 遇到 `Start-Sleep -Seconds` 大于 10 时，在结果里附一行提示（Q6）。

### P2-3 UI 会话几乎从不压缩

- **现象**：
  - `HistoryLine::of_window`（`runner/history.rs:322-349`）把 UI 的触发线定为 窗口×0.8−前缀，1.05M 窗口下约 83 万 token；目标是 min(history_budget, 触发线/2)，约 30.6 万。
  - UI 每次推理要带 9–16 万 token（ui-20261117-2 约 9 万，ui-20261123-1 约 16 万），再加上 P2-1 的低命中率，这是 UI 成本的主要来源。
  - 11-28 以后所有 UI 历史构建都是 `degraded_within_budget`：只做位置降级，从未调用 LLM 摘要。
- **说明**：压缩单的 W1"窗口跟随模型"是为 Work 会话定的。UI 是长期对话，旧轮次的价值低得多，情况不同。
- **建议**：UI 单独设上限（Q7）。例如 `RunnerOptions.ui_history_trigger_tokens` 缺省 128k、目标 48k，或在 Jarvis 的 `[session.ui]` 里写 `history_budget_tokens`。先等 P2-1 的测量结果：如果缓存能修好，这个上限可以放宽。

## 4. LLM 压缩

事实：
- 真正走 LLM 的压缩只有 2 次：11-17 的 ui-20261117-3，和 11-23 20:38 的 ui-20261123-1。
- 另有 6 次失败，都是 `summarizer returned empty text`，每次耗时 50–130 秒。11-17 那次连续失败 5 次，约 8 分钟。
- 11-28 以后全部走 `degraded_within_budget`，原因见 P2-3。

### C-1 摘要器把输出预算全花在了推理上

> 12-04：下面建议的第 1 条（调用时关闭推理）做不到，修正后的建议见 §1.1。

- **证据**：11-23 20:35 的摘要调用（`logs/aicc/aicc.51396.log` 第 884、890 行）用的模型是 `qwen3.8-flash:reasoning-low`，返回 `finish_reason: max_output_tokens`，`output_tokens 6144 = reasoning_tokens 6144`，正文为空。压缩失败单的 C 项把这个模型改到了 `:low`，但 low 档仍然把预算全部用在了推理上。
- **建议**：
  1. `llm.summarize` 的调用关闭推理或设 `reasoning_effort: minimal`；给正文单独留预算（例如 `max_output_tokens` 至少为目标摘要长度的 2 倍，再加推理上限）。
  2. 遇到空正文且 `finish_reason == max_output_tokens` 时，换不推理的档位重试一次，再走 B1 降级。
  3. 在 `opendan.context.compaction.failed` 日志里记下 `finish_reason`、`reasoning_tokens` 和 `output_chars`。

### C-2 压缩后保留的头部没用

- **现象**：ui-20261123-1 压缩后，保留的头部（`head_end_seq_after = 8`）是 `[control] perceive`、一段旧的 background_context，加上第一轮的两次工具调用：列出 cmd_skills，以及一个失败的路径 `cmd_skills/reflow`。真正有用的东西都在摘要里。
- **位置**：`runner/history.rs`（`head_end_offset` / `head_end_seq`，约 1040–1110、1256–1267 行）。
- **建议**：头部只留会话的第一条用户请求，或当前 topic 的第一条请求。`[control]` note、background 行和早期的探索性工具调用并入摘要范围。

### C-3 摘要的形态

> 12-04：下面的现象多半来自解析回退，不是设计如此，修正后的原因和建议见 §1.1。

- **现象**：摘要以一条 user 消息插入，内容是 JSON `{memory_candidates, summary, verbatim}`。`memory_candidates` 是给记忆系统用的，不是给模型的；`verbatim` 是 25 个孤立的字符串，不带上下文，而且大多已经出现在 summary 正文里。
- **建议**：
  - 模型只看 `<history_summary>` 里的 markdown 正文，正文末尾附一行 "exact identifiers: …"（去掉已经出现在正文里的）。
  - `memory_candidates` 走 perceive 管线，不进提示词。
  - Work 会话的中途重写用的是同一个格式，是否一起改见 Q8。

### C-4 只降级不摘要，信息丢得多

- **现象**：在 1M 窗口下，UI 永远到不了 LLM 摘要，只做位置降级。旧轮次被缩成标题，而标题又有 P1-1 的问题，模型只能用 `--turn N` 回读。
- **建议**：
  1. 先做 P1-1，让标题带上 intent 和首行输出。
  2. 降级时，每个旧轮次保留 assistant 自己的回复文本，这通常就是那一轮的结论。
  3. 配合 P2-3 降低 UI 的触发线，让 LLM 摘要真正有机会运行。

## 5. 让 Jarvis 理解 LLM 用途的边界，按用途创建 work（M，12-04 加）

### 5.1 这次用途更新的目的：把边界说清楚

`94d47d0b2`（11-30）把 AICC 的 LLM 用途从 7 个拆到 12 个（`frame/aicc/driver_metadata/logical-tree/default.logical-tree.json`，设计见 `design/aicc/aicc 逻辑模型目录.md:92`）。每个用途有一个设计目的，它的边界——能不能联网、要不要工具调用、用哪一档模型、思考开多少——都是这个目的的一部分，是故意的，不是缺陷。`llm.code` 和 `llm.write` 不联网就是这样：联网查找归 `llm.research`、`llm.explore`（以及对话用的 `llm.chat`）；代码和写作只对着交给它的材料工作。

所以 Jarvis 要做到三点：

1. 知道每个用途是做什么的；
2. 按 work 的目的选用途；
3. 按边界拆分工作（先调研、后写作），不绕过边界（不让写作的 work 自己去网上搜）。

12 个 LLM 用途（目的取自逻辑目录的注释和 AI Center 的文案 `frame/desktop/src/i18n/ai-center-usecases.ts`；默认模型取自逻辑树里权重最高的几项）：

| 用途 | 设计目的 | 边界 | 默认排前的模型 | Jarvis 在哪里用 |
| --- | --- | --- | --- | --- |
| `llm.chat` | 通用对话，默认入口 | 可联网；各家主力模型 | gpt-standard、claude-sonnet、gemini-flash | 对话；Goal 激活；不属于下面各类的 work |
| `llm.plan` | 开工前拆步骤的高质量规划 | **不联网**；旗舰、思考开满；要求 tool_call、json_schema、32k | gpt-max:xhigh、gpt-pro、claude-fable | 只给 plan 会话 |
| `llm.code` | 写、改、解释代码，读现有项目 | **不联网**；pro 档；要求 tool_call、json_schema、32k | gpt-pro、gpt-codex、claude-opus | 改代码的 work / Todo；读代码的 exploration |
| `llm.write` | 撰写、改写、润色给人看的文字 | **不联网**；general 档 | gpt-mini:high、claude-sonnet、gemini-flash | 产出文章、邮件、帖子、文档的 work / Todo |
| `llm.find` | 配合本地文件索引和检索工具，在本机和 Zone 的文件里找东西 | **不联网**；utility 档；要求 tool_call | gpt-mini、claude-haiku、gemini-flash-lite | 在主人的文件里找东西的 work / Todo |
| `llm.research` | 联网深入研究一个题目并汇总 | 可联网；旗舰、思考开满，贵；要求 tool_call、32k | gpt-pro:xhigh、claude-opus、gemini-pro | 结果就是一份调研的 work / Todo |
| `llm.explore` | 联网快速查一件事 | 可联网；general 档 | gpt-mini:medium、claude-sonnet | 程序里的单步查询（xllm）；对话里的快查由对话自己做 |
| `llm.translate` | 翻译 | utility 档 | gpt-mini、gemini-flash | 程序里的单步翻译（xllm） |
| `llm.summarize` | 总结、抽取，本地优先 | utility 档 | gpt-mini、gpt-nano、gemini-flash-lite | 程序里的单步总结（xllm）；宿主的历史压缩 |
| `llm.swift` | 极速响应，一次性判断 | 关闭或降低思考；fast 档 | gpt-mini、claude-haiku:low | 程序里的短分类、是非判断（xllm） |
| `llm.vision` | 带图的对话 | 可联网；要求视觉、32k | gpt-mini、gemini-flash | 程序里带图的单步（xllm） |
| `llm.media` | 理解文档、图片、音视频等媒体文件 | 要求视觉、32k；音视频输入还没进 LLM 接口 | gemini-flash:low、gemini-pro | 经 `llm_understand_media`，不做 work 的模型 |

（`llm.fallback` 是管理员打开的兜底，不由 Jarvis 选。）

边界落到 Jarvis 的做法上：

- **联网。** 逻辑树的 `web_search` 只标在 `llm.chat`、`llm.research`、`llm.explore`、`llm.vision` 上（`design/aicc/frozen_user_api.md:186`），其余一律关闭。`llm.code`、`llm.write` 的 work 需要网上的事实（某个库现在怎么用、近况、价格、引文）时，先由 `llm.research` 的 work / Todo（或者对话）查好，写进它的任务里交给它；它自己不查，也不借浏览器手册去搜。抓取要处理的页面（写抽取程序时打开目标站）、打开正在测试的站点，属于 work 本身的输入和检查，不算查资料。
- **工具调用。** `llm.find`、`llm.code`、`llm.plan`、`llm.research` 把 tool_call 写进了门槛（min_line）；`llm.write`、`llm.chat` 没写。work 的请求带工具，tool_call 是请求自身的硬约束（`design/aicc/aicc_router.md` §11.5），默认展开会滤掉不支持的模型。某一层（主人自己、路由组）给 `llm.write` 选了不支持工具调用的模型时会怎样，还没核实（§7 的 DV）。
- **成本。** `llm.plan`、`llm.code`、`llm.research` 是旗舰或 pro 档；`llm.find`、`llm.translate`、`llm.summarize`、`llm.swift` 是便宜的小模型。查一件事不开 `llm.research`；程序里的小步骤不用 work 的模型。
- **名字撞车。** Jarvis 的 behavior `explore`（plan 的只读调查，默认模型 `llm.code`）和用途 `llm.explore`（联网快查）不是一回事，提示词里要写清楚。

### 5.2 现状：Jarvis 不知道这些用途

- 模型按 behavior 写死（`[model] preferred`）：

  | behavior | 模型 | 用在哪里 |
  | --- | --- | --- |
  | `chat_route`、`groupchat_route` | `llm.chat` | 对话 |
  | `analyze_intent` | fork，跟随对话 | 意图分析 |
  | `plan_simple` | `llm.plan` | plan 会话 |
  | `work_simple` | `llm.chat` | 单件 work；plan 的 `todo add` |
  | `explore` | `llm.code` | plan 的 `todo explore` |
  | `skill_import` | `llm.chat` | 把文字做成 skill |
  | `goal` | `llm.chat` | Goal 激活 |

- behavior 的 `preferred` 盖在会话的 `llm_context.model` 上（`runner/live.rs:193` `context_config`，`protocol/behavior.rs:766`），会话自己没有地方指定模型；`create-worksession`、`todo add`、`todo explore` 都没有选模型的参数（`xagent_cli.rs:101`、`:120`、`:124`）。
- 结果：
  - 写代码的 work（比如 T05 那类建站、改抓取程序）和写文章的 work 都跑在 `llm.chat` 上，主人在 AI Center 给 `llm.code`、`llm.write` 配的模型，Jarvis 的 work 一次都用不到。
  - 写作的 work 现在能顺手联网，正是新用途要分开的事。
  - 只有 explore 用了 `llm.code`，哪怕它查的是网上的东西。
- 提示词里没有一处讲用途的目的。只有 xllm 和 buckyos_admin 手册提到用途名，而且已经过时：
  - `apps/jarvis_agent/agent/cmd_skills/xllm/SKILL.md:43`：说联网搜索在 `llm.chat`、`llm.plan`、`llm.vision` 上可用。按逻辑树应是 `llm.chat`、`llm.research`、`llm.explore`、`llm.vision`；`llm.plan` 不联网。
  - `cmd_skills/xllm/references/runs.md:3` 的例子里没有新用途；`:5` 说兜底 LLM 覆盖 chat/plan/code/swift/summarize/translate/vision，现在是 12 个。
  - `cmd_skills/buckyos_admin/references/providers.md:4`：说预装 29 个用途，现在是 35 个。

### 5.3 建议

**M1 机制：`--model <用途>`**

- 参数：
  - `create-worksession`、`todo add`、`todo explore` 加 `--model <usecase>`；
  - `todo update --model` 只在没有 attempt 运行时能改（和 `--runtime` 一样）；
  - `todo retry` 沿用原来的选择。
- 存储和优先级：
  - 存为会话配置里的显式选择（例如 `SessionSection.model`，`protocol/config.rs:401`）。
  - `context_config` 在叠完 behavior 之后再套上它，优先级是：会话的显式选择 > behavior 的 `preferred` > Agent 的基础 `llm_context`。
  - fork 出的分支本来就跟随调用方，不用另外处理。
- 默认值和继承：
  - 不给时照旧用 behavior 的默认值（`work_simple` 是 `llm.chat`，`explore` 是 `llm.code`）。
  - 子 work 不继承父 work 的选择（Q11）。
  - `--class plan_simple` 带 `--model` 时报错：plan 自己固定用 `llm.plan`，由它给每个 Todo 选（Q10）。
- 校验（Q9）：
  - 只收 `llm.` 加一段名字的用途，不收规格、家族和精确模型；`llm.plan`、`llm.fallback` 直接拒绝。
  - 名字是否存在交给 AICC：创建时用现有的窗口查询（`runner/window.rs` 的 `ContextWindowSource`）问一次，AICC 不认识就报错，免得子会话第一次推理时才失败。逻辑树随配置订阅更新，用途可能被删或改名，这一步也能接住提示词里过期的名字。
  - 单步用途（`llm.swift` 等）不该做 work 的模型，这一点只写在提示词里，宿主不拦。
- 选择要看得见：
  - `todo list`、`<plan_todos>`、tick 行、`sessions --children`、worklog 的 `Created` 条目都显示用途；
  - analyze_intent 结果里的 `work` 对象加必填字段 `model`，分析时就必须想一下用哪个。
- 不加"按手册自动选模型"的机制（比如在 SKILL.md 的 front matter 里声明用途）：模型由创建者按目的选，符合"机制越少越好"。

**M2 提示词：讲清每个用途的目的和边界**

每个用途只在一处讲清楚，按读者分两处：创建 work 的人看 work 用途（`work_request_rule.inc`）；程序里的单步调用看单步用途（xllm 手册）。

- `behaviors/work_request_rule.inc`（analyze_intent、goal、plan_simple 都包含它）的 "What a work session needs" 加第 4 条。草稿：

  ```
  4. The model it runs on (`--model`). Each LLM usecase of the Zone has one purpose, and its limits — web search or none, the class of model — are part of that purpose, not gaps. Choose by what the work mostly does, and split work along the limits instead of working around them.
     - `llm.code`: writes, changes, builds, debugs or reviews code — programs, scripts, packages, sites, check scripts, extraction programs — or reads a codebase to answer about it. No web search.
     - `llm.write`: its result is text for people — an article, a mail, a post, a document, a long report — or a rewrite or polish of one. No web search.
     - `llm.research`: studies a subject on the web in depth and pulls the findings together; the synthesis is its result. Flagship models and costly: for a study, not for a single fact.
     - `llm.find`: finds files and content on the owner's devices and in the Zone with the local index and search tools. No web search.
     - `llm.chat` (when you leave it out): everything else — operating devices and the system, converting or moving files, generating media with the AIGC commands, errands of mixed kinds. It may search the web.
     `llm.code` and `llm.write` work from the material they are given: the codebase, the files, the facts in the task. Facts they need from the web (how a library works now, recent events, prices, sources to cite) are found first — by a `llm.research` work or Todo, or by the conversation — and written into their task; they do not search for them, through a browser neither. Fetching the pages a program will process, or opening the site under test, is part of the work, not a search. A work of two kinds is a plan with a Todo of each kind (research, then write), or a work of the kind of its deliverable when the material is already at hand. `llm.plan` belongs to plan sessions. The other usecases (`llm.explore`, `llm.translate`, `llm.summarize`, `llm.swift`, `llm.vision`, `llm.media`) serve single model steps (`xllm --model`, `llm_understand_media`) and are never a work's model.
  ```

- `analyze_intent.toml`：
  - "Creating" 的命令行加 `[--model <usecase>]`；
  - 结果 schema 的 `work` 加 `model`；
  - `report` 里说明 work 用哪类模型，先调研再写作时说明分了哪两步。
- `goal.toml`：创建 work 的命令行加 `[--model <usecase>]`。
- `plan_simple.toml`：
  - `todo add`、`todo explore`、`todo update` 的语法加 `--model`。
  - "Where a Todo runs" 旁边加一段：exploration 默认 `llm.code`；网上的调查用 `--model llm.research`，在主人文件里找用 `llm.find`；行为 `explore` 不是用途 `llm.explore`。
  - 写作 Todo 排在调研 Todo 之后（`--after`），调研的结论写进写作 Todo 的 `--evidence` 或任务；验证 Todo 和它验证的对象用同一类模型。
- `cmd_skills/opendan_agent_dev/SKILL.md:14`：`create-worksession` 的例子带上可选的 `--model`。
- xllm 手册：
  - 改正 5.2 列出的三处。
  - `--model` 的说明改成按这一步的目的选用途。草稿：

    ```
    Choose the route by the purpose of the step; a usecase's limits are part of its purpose:
    - `llm.swift`: a quick one-shot judgment or classification; thinking off or low.
    - `llm.summarize`: condense or extract from a text; small models, local first.
    - `llm.translate`: translate a text.
    - `llm.write`: draft or polish text for people; no web search.
    - `llm.code`: write or explain code; no web search.
    - `llm.explore`: look one thing up on the web.
    - `llm.research`: study a subject on the web in depth; flagship models, costly.
    - `llm.vision`: a question about an image.
    - `llm.chat` (default): anything else; may search the web.
    Media files and PDFs go to `llm_understand_media`. `buckyos ai routing` shows the model each usecase uses in this Zone.
    ```

- `buckyos_admin/references/providers.md`："29 个"改成不写数目，指向 `buckyos ai routing`。

**M3 behavior 的默认值**

- `work_simple` 保持 `llm.chat`，`explore` 保持 `llm.code`，`plan_simple` 保持 `llm.plan`，`goal` 保持 `llm.chat`（激活主要是判断和派活）。
- `skill_import` 产出的是手册文字，可以改成 `llm.write`（Q12）。它的来源在创建前已经由分析放进 `skills_drafts/.inbox/`，不需要联网。

**M4 提示词以外、同一类的默认值**（agent_tool 代码，这里只记下，建议另起一单）

- `llm_understand_media` 的默认模型仍是 `llm.vision`（`frame/agent_tool/src/llm_understand_media.rs:48`），音频分析和术语提取用 `llm.chat`（同文件 49 行、`llm_understand_media/terms.rs:19`）。按目的应是 `llm.media`，设计文档写的也是 `default_model = "llm.media"`（`design/llm_context/LLM Understand Media.md` §4.4）。
- `llm_explore`（只读探索代码库）默认用 `llm.summarize`（`frame/agent_tool/src/llm_explore.rs:55`），按目的应是 `llm.find` 或 `llm.code`（Q13）。

**M5 以后用途再更新时**

- 提示词里的用途说明是逻辑树的一份转述。逻辑树增删、改名用途，或者改了 `web_search`、`min_line`，都要同步：
  - `behaviors/work_request_rule.inc`
  - `plan_simple.toml`
  - xllm、buckyos_admin 手册
- 建议在 AGENTS.md 的 cmd_skills 联动表加一行："AICC 默认逻辑树的 LLM 用途（增删改名、目的、`web_search`、`min_line`）" → 上面几处。
- Zone 里的逻辑树会随配置订阅先于 Jarvis 包更新。提示词过期的名字由 M1 的创建时校验接住。

### 5.4 实施顺序

1. M1 和 P1-5 一起做（都改 `cmd_create_worksession` 和 `todo add`），加单测。
2. M2、M3、M5 和 P1-3、P2-2 的提示词改动放在同一批，按 AGENTS.md 联动表核对 xllm、opendan_agent_dev、buckyos_admin 手册。
3. 真实模型样例验收（§7）。
4. M4 和 C-1 的第 ③ 条另起单。

## 6. 待裁决

- **Q1**（P1-2a）Todo 的任务全文放哪里。建议：只放 system 的 `## objective`，第一条消息只引用它。
> OK 
- **Q2**（P1-4）`self.md` 是否只给 UI / group 会话装配；谁能改它（owner 还是自我改进 Goal）。建议：只给 UI / group；Goal 可以提出修改，由 owner 确认。
> 另一个贡献者的实验发现self.md的更新机制因为LLM缓存的问题，会让同时开始的2个不同session的推理产生歧义，所以决定先禁用self.md这个机制。
- **Q3**（P1-5）`create-worksession` 的 `--objective` 是否设长度上限。建议：设一个上限（例如 600 字符），超出时报错，提示把细节放进 `--msg @file`；`--msg` 不设上限。
> 不用,打个警告日志就好了。
- **Q4**（P1-7）父对话摘录的时间范围：当前 topic，还是最近 X 小时。建议：当前 topic，最多 6 条。
> 这个要看长度。
- **Q5**（P2-1）先按 §3 的步骤测量再改，还是直接加 `prompt_cache_key`。建议：先测；第 1、2 步都是只读的。
> 按你的建议
- **Q6**（P2-2）是否加运行时防护（UI shell 里长 sleep 时附提示）。建议：先改提示词，观察一周再定。
> 不用加，这个本来就是依赖LLM的决策力
- **Q7**（P2-3）UI 历史上限的缺省值。建议：触发 128k、目标 48k，并允许 `[session.ui]` 覆盖。
> 好
- **Q8**（C-3）摘要形态的改动是否同时用于 Work 会话的中途重写。建议：一起改，都只给模型看正文。（12-04：正常路径已经只给正文和 `<keep_exact>`，见 §1.1；剩下的问题是 `keep_exact` 要不要去掉正文里已有的条目。建议：去掉。）
> 按你的建议
- **Q9**（§5 M1）参数名和取值范围。建议：叫 `--model`，和 xllm、behavior 的 `[model]` 一致；只收 `llm.*` 用途名，拒绝 `llm.plan`、`llm.fallback`、规格、家族和精确模型；名字是否存在在创建时问 AICC；单步用途不拦，只在提示词里说。备选：叫 `--usecase`，和 `buckyos ai usecase` 一致。
> 按你的建议
- **Q10**（§5 M1）`--class plan_simple` 能否带 `--model`。建议：不能，由 plan 给每个 Todo 选。备选：作为它的 Todo 的默认值。
> 按你的建议
- **Q11**（§5 M1）子 work 是否继承父 work 的模型。建议：不继承，没给就用 behavior 的默认值。
> 按你的建议
- **Q12**（§5 M3）`skill_import` 是否改用 `llm.write`。建议：改。
> 按你的建议
- **Q13**（§5 M4）`llm_understand_media` 改用 `llm.media`、`llm_explore` 改用 `llm.find` 或 `llm.code`，是否放进本单。建议：另起一单，和媒体管线一起定。
> 另起一单，这个是要专门做的。现在的多模态模型肯定都能支持视觉视频，但对pdf,音频等的支持各自不同
- **Q14**（C-1）默认逻辑树里 `llm.summarize` 是否优先选不推理的档位（AICC 元数据，含本地模型的 `:reasoning-thinking`）。建议：是，另起 AICC 单。
> 是
- **Q15**（§5 M5）AGENTS.md 的 cmd_skills 联动表是否加一行“AICC 默认逻辑树的 LLM 用途”，指向 `work_request_rule.inc`、`plan_simple.toml`、xllm 和 buckyos_admin 手册。建议：加。
> 是

## 7. 验证

- **单测**：
  - P1-1：Windows 命令渲染。
  - P1-2b：`process_done` 不重复。
  - P1-6：未启动的子会话在 tick 里的写法。
  - P1-7：摘录过滤。
  - P1-8：`[outcome error: …]`。
  - C-3：回复前后带文字、JSON 被截断时的解析（取出对象，或判为失败），不再把原文当摘要。
  - §5 M1：会话显式模型 > behavior `preferred` > Agent 基础的优先级；校验（拒绝 `llm.plan`、精确模型、未知用途）；`todo retry` 沿用；`todo update --model` 在运行中被拒；`--class plan_simple --model` 报错。
  - 跑 `cargo test -p libopendan --test work_simple_async --test plan_wait --test memory_recall --test xagent_cli --test xagent_lib`（Windows 上的已知失败见 DV 记忆）。
- **提示词改动**：每个 `behaviors/*.toml` 仍能解析；`cmd_skills` 按 AGENTS.md 的联动表核对（xllm、opendan_agent_dev、buckyos_admin）。
- **真实模型样例**（§5）：
  - analyze_intent 四个请求，看 `create-worksession` 的参数和结果里的 `work.model`：
    - "把这份会议记录改写成给客户的邮件"（材料在对话里）→ `llm.write` 的单件 work，材料写进任务；
    - "修好仓库里 Y 的 bug" → `llm.code`（plan 时看它的 Todo）；
    - "写一篇介绍 Z 最新进展的文章" → plan，先一个 `llm.research` 的 Todo，再一个 `--after` 它的 `llm.write` 的 Todo，调研结论进写作 Todo 的任务；
    - "把我电脑上去年的发票都找出来" → `llm.find`。
  - `tests/plan_replay.rs` 加一个用例：plan 给代码改动、网上调查、写文档三类 Todo 分别选模型，写作 Todo 排在调研之后。
  - 读 `llm.write` 的 work 的 transcript：它没有去搜网（没有 `agent-browser` 搜索、没有请求联网），缺事实时在报告里说缺什么。
- **DV**：
  - opendan 热替换后，跑一次 UI 对话加一个 plan，看最后一次推理的 snapshot：头部、标题、重复内容、摘录。
  - P2-1：用 aicc 日志统计 UI run 的 cache 命中率，改动前后对比。
  - C-1：人为把 UI 的触发线调低，触发一次压缩，确认摘要正文非空，并看压缩后下一次推理的表现。
  - §5：aicc 日志 `aicc.llm.input` 行里，子会话请求的 `request_model` 是选定的用途，`exact_model` 是主人在 AI Center 给它配的模型；边界生效：`llm.write`、`llm.code` 的请求在 route trace 里联网搜索是关闭的。主人给 `llm.write` 选一个不支持工具调用的模型，确认 work 的请求跳到下一层，而不是报错。

## 8. 实施记录（2026-12-04，未提交）

按 §6 的裁决实施。路径相对 `buckyos/src/`。

### 8.1 宿主（libopendan、agent_tool）

| 项 | 改动 | 位置 |
| --- | --- | --- |
| §5 M1 `--model` | `create-worksession`、`todo add|explore|update` 收 `--model <usecase>`；存为 `SessionSection.model`（会话）、`TodoRecord.model`（Todo），叠完 behavior 之后写进 `llm_context.model`，所以优先级是 会话显式 > behavior `preferred` > Agent 基础。`todo retry` 沿用；`todo update --model` 和 `--runtime` 一样只在没有 attempt 运行时可改；`default` 退回 behavior 的模型；子 work 不继承（Q11） | `agent_tool/src/todo_tools.rs`（`work_model_arg`、`NOT_A_WORK_MODEL`），`lib_opendan/src/api.rs`（`create_sub_session`），`runner/live.rs`（`own_run_context`），`todos.rs`（`child_spec`），`xagent_cli.rs` |
| M1 校验（Q9、Q10） | 只收 `llm.` 加一段名字；`llm.plan`、`llm.fallback`、规格、家族、精确模型都拒绝。入口 behavior 是 plan（`preferred = "llm.plan"`）时带 `--model` 报错。名字交给 AICC：`check_zone_usecase` 查 `routing.usecases`，不认识、已删除、不是 LLM、`uncovered` 都报错；没有 AICC（单测、离线）时打 warn 跳过 | `api.rs` `check_zone_usecase` |
| M1 看得见 | `todo list` 的 `model="…"`，工作会话看到的计划列表（`lines_for_worker`），plan 的 tick 行（`T03 标题 (attempt 1, llm.write): …`），`create-worksession` 的输出，worklog `Created.model` | `todo_tools.rs`、`runner/todos.rs`、`protocol/worklog.rs` |
| P1-1 | 显示的命令行保留原文（不再按 bash 切分，反斜杠不丢），截到 120 字；`shorten` 的头是标题加 `— intent: …`；Summary 级是有内容的摘要，或状态加结果开头 600 字；Title 级加结果第一行（160 字） | `agent_tool/src/lib.rs`，`runner/history.rs` |
| P1-2a（Q1） | Todo 的任务全文只在 system 的 `## objective`；第一条消息只有 Todo id、attempt、模式、标题和角色说明，并指向 `## objective` | `todos.rs` |
| P1-2b | `process_done` 后面紧跟着带 `<process_result` 的输入时，不再渲染它的 report；`suspended → …` 行保留 | `runner/history.rs`（`settle_done_report`） |
| P1-2d | 见 8.4 | `memory/observation.rs` |
| P1-3 | 问题和回答不再塞进结果 JSON，而是作为 `<clarifications>` 跟在 `<process_result>` 后面；`asks_field` 只是元素名 | `runner/reports.rs`（`asks_of`）、`outcome.rs`、`reconcile.rs`、`assembler.rs`（`clarifications_text`），`protocol/behavior.rs` 注释，`design/opendan/xAgent.md` |
| P1-4（Q2） | `self.md` 机制关闭：Catalog 不再读它，冻结的 `identity.self` 也不再装配（字段留着，只为能读旧会话），不计入 catalog revision；Jarvis 包删掉 `self.md`（未改过的副本随模板同步删除）；`buckyos pikg init` 不再生成它（buckyos-websdk `cli/modules/pikg.ts`、`doc/modules/pikg.md`，未提交） | `state/behaviors.rs`、`runner/assembler.rs` |
| P1-5（Q3） | `--objective` / `--msg` 收 `@<path>`；空 objective 拒绝；objective 超过 600 字只打 warn（`opendan.sub_session.long_objective`），不设上限 | `xagent_cli.rs`、`api.rs` |
| P1-6 | tick 行按子会话的真实状态写：`created X ago, not started yet`、`paused`、`waiting for an answer`、`backing off after errors`、`running for X`；表头不再说 running | `runner/todos.rs`、`runner/ticks.rs` |
| P1-7（Q4） | 摘录按长度：总共 3000 字、每条 600 字；去掉 background、`<process_result>`、`<plan_todos>`、`<context_switch>`、格式纠正、`[control]`、`[outcome` 和纠正步；JSON 回复只取 `reply` | `api.rs`（`dialogue_excerpt`） |
| P1-8 | worklog `Outcome` 加 `error`（类型加第一行消息，240 字），历史行 `[outcome error: PROVIDER_UNAVAILABLE …]`；记忆不可用的行写明原因 | `protocol/worklog.rs`、`runner/outcome.rs`、`runner/history.rs`、`runner/memory_batch.rs` |
| P2-3（Q7） | UI 历史上限缺省 触发 128k、目标 48k；`[session.ui]` 的 `history_trigger_tokens` / `history_target_tokens` 可覆盖（0 = 不设上限） | `runner/mod.rs`、`template.rs`、`protocol/config.rs`、`runner/history.rs`（`of_window`） |
| C-1 ①② | 摘要调用的 `max_completion_tokens` = 8192 + 2 × 4096 = 16384；正文为空时错误里带 `finish_reason`、`reasoning_tokens`、`output_tokens`、`output_chars`，`max_output_tokens` / `length` 时写明输出预算花在了推理上（走 B1 降级）。注意：AICC 按 `estimated_output_tokens` 过滤，输出上限低于 16k 的 `llm.summarize` 模型会被排除 | `agent_tool/src/llm_compress.rs` |
| C-2 | 头部只留开场请求：第一条不是宿主 note（`[control]`、`[outcome`、Turn 行）、也不只是 background 的用户消息，连同它前面的；第一轮的调用和结果并入摘要。没有这样的请求就不留头部 | `llm_compress.rs`（`choose_head`、`is_request`） |
| C-3（Q8） | 取回复里最外层的 JSON 对象（摘要调用本来就带 json_schema）；取不出或 `summary` 为空算失败、走 B1，不把原文塞进历史；`keep_exact` 去掉正文里已有的条目 | `llm_compress.rs` |
| C-1、C-2、C-3 的 TS 版 | xllm 的 TypeScript 运行时和 Rust 共用压缩向量，同样改了：`SUMMARY_CALL_MAX_TOKENS`、开场请求作 head、最外层 JSON 对象、keep_exact 去重；向量 `compress.json` 已重生成（`plain_text_reply_is_the_summary` 改名为 `a_plain_text_reply_is_an_error`）；设计文档 `design/llm_context/LLM Compress.md` 同步 | buckyos-websdk `src/xllm/runtime/compress.ts`、`tests/xllm/compress.test.ts`（未提交）；`agent_tool/src/xllm_vectors.rs` |
| C-4 | ① 即 P1-1；② 不用改：分级只缩工具结果，assistant 自己的文字（UI 的最终回复也是）一直全文保留（`history.rs` 的 `AssistantMessage` / `Step` 分支）；③ 即 P2-3 | — |

### 8.2 提示词与手册（Jarvis 包）

- M2：`behaviors/work_request_rule.inc` 加第 4 条（work 的五个用途、边界、按边界拆分、单步用途不做 work 的模型、Zone 没有模型的用途在创建时报错）；P1-5 的完整句子、`@file` 写在第 1 条之后。
- `analyze_intent.toml`：命令行 `--behavior work_simple [--model <usecase>]`，plan 不带；objective 一两句、细节进 `--msg`；`report` 说明用哪类模型、分了哪两步；结果 schema 的 `work` 加必填 `model`。
- `goal.toml`：同样的命令行和 objective 写法。`plan_simple.toml`：`todo add|update` 的 `--model`，"Where a Todo runs" 加 model 一条（exploration 默认 `llm.code`，网上调查 `llm.research`，主人文件 `llm.find`，behavior `explore` ≠ 用途 `llm.explore`，写作排在调研后，验证用同类模型）。
- M3（Q12）：`skill_import` 改 `llm.write`。
- P1-3：`chat_route`、`groupchat_route`、`analyze_intent` 改说 `<clarifications>` 跟在结果旁边。
- P1-4：`role.md` 重写成中性的身份加两条通用约束（语言、证据优先），去掉 "coding agent harness"。
- P2-2（Q6 不加运行时防护）：`chat_route`、`groupchat_route` 写明边界（写或改代码与程序、试跑超过一两轮、等长命令都交出去），不 `sleep` / `Start-Sleep`、不轮询。`ui_core` 的"小改动"按 browser 手册的口径列（暂停/恢复来源、少几篇、频率、花园读哪些来源），换域名、改抽取、花园页面上显示的东西都是 work。
- P1-2c：`ui_core` 只留命令和参数（工作会话三条命令、perceive 每条要带什么）；回复模式、转发、perceive 的规则留在 behavior。原来只在 ui_core 里的"转述失败、部分结果和剩下的事"挪进 `chat_route`、`groupchat_route`；"plan 报告的 `Remembered` 不再记"补进 `groupchat_route`。
- 手册：xllm `SKILL.md` 按目的选用途（草稿照 5.3），联网用途改正为 `llm.chat`、`llm.explore`、`llm.research`、`llm.vision`，浏览器兜底只限这四个；`references/runs.md` 的例子和兜底覆盖（逻辑树的 `fallback_llm`：12 个全覆盖）；`buckyos_admin/references/providers.md` 去掉"29 个"；`opendan_agent_dev` 的 `SKILL.md`、`references/{sessions,authoring,deployment}.md`（`--model`、`@file`、不再有 `self.md`）。
- M5（Q15）：AGENTS.md 的 cmd_skills 联动表加一行"AICC 默认逻辑树的 LLM 用途"。

### 8.3 没做的

- P2-1 测量（Q5）：要对真实 OpenAI 发同一个大请求若干次（带和不带 `response_format`），用的是和主人自己 CLI 共用的额度；原始的 UI 请求快照在 Windows DV（Zone `lzctest`）上。留到 §7 的真实模型验收一起做。
- §7 的真实模型样例与 DV。
- 另起的单：M4 / Q13（`llm_understand_media` 默认 `llm.media`、`llm_explore` 的默认用途，各模型对 pdf / 音频的支持不同），C-1 ③ / Q14（默认逻辑树里 `llm.summarize` 优先不推理的档位，AICC 元数据）。

### 8.4 P1-2d 的原因

会话数据在 Windows DV 上，没有对照实际数据，只从代码确认：

- 不是 run 失败丢了状态：输入、background 行和记忆观察状态（含 `shown`）在 run 开始前一起提交（`runner/drive.rs` `commit_input_batch`、`runner/receipts.rs`），402 失败的 run 不会让下一批重复显示。
- 原因是 topic 切换：回复的 `topic.title` 与上一个标题按词的 Jaccard 距离 ≥ 0.5 就算切换，切换时清空 `shown`（原设计 `design/opendan/Agent Memory 认知管理需求.md`）。同一件事做久了，标题改写很容易跨过这条线，旧 hint 的行还在窗口里，又被显示一遍。ui-20261117-2 没有压缩过，`shown` 只会在这里被清。
- 改法：切换和清空 topic 都不再清 `shown`，只在上下文重建（Fork、压缩、重建）时清——那时旧行才真的不在了。设计文档同步改了。没做"压缩后只给一行 unchanged"：压缩后摘要里未必有那条 hint，再给全文更稳。

### 8.5 测试

- 新增或改过的单测：`a_todo_runs_on_the_usecase_chosen_for_it`、`a_work_runs_on_the_usecase_its_creator_chose`（M1）、`create_worksession_reads_its_texts_from_files`（P1-5）、`a_command_line_is_shown_as_written`（P1-1）、`a_returned_sub_contexts_result_shows_once`（P1-2b、P1-8）、`a_dialogue_excerpt_keeps_what_was_said`（P1-7）、`a_tick_tells_a_work_session_that_never_started`（P1-6）、notify 的 `<clarifications>`（P1-3）、`long_chat_capped`（P2-3）、`the_head_is_the_opening_request`、`the_summary_is_the_object_in_the_reply_or_a_failure`、`keep_exact_lists_only_what_the_summary_does_not_say`（C-2、C-3），`memory_component` 的 topic 切换不清 `shown`（P1-2d）；旧 head 形态的断言（`context_limit`、`l1`、`llm_compress`、TS `compress.test.ts`）改成新形态；`plan_simple_async` 的 T02 断言改看 system；loader 的身份断言改成新 `role.md`。
- 结果（本机 Linux）：libopendan `context_limit` 11、`crash` 25、`goal_session` 60、`l1` 25、`memory_component` 28、`memory_recall` 13、`memory_sessions` 11、`notify` 5、`plan_simple` 3、`plan_wait` 9、`retry` 7、`serial_work` 7、`session_control` 12、`ui_chat` 15、`work_simple_async` 27、`xagent_cli` 18、`--lib` 113 全过；`plan_simple_async` 用 `--test-threads=1` 9 个全过；`agent_tool --lib` 380 过；`opendan` loader 34 过；websdk `jest tests/xllm` 308 过、`test:xllm:deno` 70 过、`deno test cli/tests/pikg_test.ts` 39 过；Jarvis 每个 behavior 能解析，`analyze_intent` 的 schema 是合法 JSON 且 `work.model` 必填。
- 已知失败，HEAD（`3eb185534`）上同样失败：`plan_simple_async` 并行跑时 7 个（单线程全过）；`xagent_lib` 的 `the_host_completes_a_workspace_delegation_chain_without_wait_timeouts`（3 秒超时，子会话没被启动）。和本单无关：`agent_tool` 的 3 个 `grep_tool`（本机没有 `rg`），`opendan` 的 `browser::` 12 个和 loader 的 `the_agents_browser_is_served_over_krpc`（并行时失败，单跑通过）。

