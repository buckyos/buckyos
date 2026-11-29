# Jarvis 提示词 Review 后续：上下文质量、UI 成本与 LLM 压缩（TODO）

日期：2026-11-29

状态：**待 review / 裁决**（§5 的 Q1–Q8）。同一次 review 的 P0 四项已实施、未提交（§0）。

来源：2026-11-29 对 Windows DV（Zone `lzctest`，Agent `jarvis.lzctest.bns.did`）11-27～11-29 约 30 个 session 的 review。看的是每个 run 最后一个 snapshot（即最后一次推理的完整输入），以及 `logs/aicc`、`logs/opendan`，另外对照了 ui-20261123-1 压缩前后的两个 run。模型主要是 `gpt-6.1-sol`（work / explore）、`gpt-6-astra`（plan）和 `deepseek-v4.1-flash`（11-28 以前的 UI 与部分 work）。

范围：Jarvis 包的提示词（`apps/jarvis_agent/agent/`），libopendan 宿主怎样把历史、输入、子会话信息渲染给模型，UI 会话的成本，LLM 压缩。AICC 只涉及 P2-1 的排查。

路径均相对 `buckyos/src/`，另注明的除外。行号以 `38493ae8d` 加上 P0 未提交改动为准，实施时请重新定位。

相关单：[提示词机械构造整改](./opendan-prompt-mechanics-todo.md)（C1 按位置降级、E4 `<process_result>`）、[窗口回到模型上限与压缩质量](./opendan-context-window-compaction-todo.md)（W1 窗口跟随模型）、[压缩失败卡死会话](./fixbug-jarvis-silent-after-compaction-failure.md)（B1 降级、B2 退避）、[Jarvis 默认聊天与会话路由](./jarvis-chat-route-todo.md)。

## 0. 已做：P0 四项（2026-11-29，未提交）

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

## 5. 待裁决

- **Q1**（P1-2a）Todo 的任务全文放哪里。建议：只放 system 的 `## objective`，第一条消息只引用它。
- **Q2**（P1-4）`self.md` 是否只给 UI / group 会话装配；谁能改它（owner 还是自我改进 Goal）。建议：只给 UI / group；Goal 可以提出修改，由 owner 确认。
- **Q3**（P1-5）`create-worksession` 的 `--objective` 是否设长度上限。建议：设一个上限（例如 600 字符），超出时报错，提示把细节放进 `--msg @file`；`--msg` 不设上限。
- **Q4**（P1-7）父对话摘录的时间范围：当前 topic，还是最近 X 小时。建议：当前 topic，最多 6 条。
- **Q5**（P2-1）先按 §3 的步骤测量再改，还是直接加 `prompt_cache_key`。建议：先测；第 1、2 步都是只读的。
- **Q6**（P2-2）是否加运行时防护（UI shell 里长 sleep 时附提示）。建议：先改提示词，观察一周再定。
- **Q7**（P2-3）UI 历史上限的缺省值。建议：触发 128k、目标 48k，并允许 `[session.ui]` 覆盖。
- **Q8**（C-3）摘要形态的改动是否同时用于 Work 会话的中途重写。建议：一起改，都只给模型看正文。

## 6. 验证

- **单测**：
  - P1-1：Windows 命令渲染。
  - P1-2b：`process_done` 不重复。
  - P1-6：未启动的子会话在 tick 里的写法。
  - P1-7：摘录过滤。
  - P1-8：`[outcome error: …]`。
  - C-3：摘要渲染。
  - 跑 `cargo test -p libopendan --test work_simple_async --test plan_wait --test memory_recall`（Windows 上的已知失败见 DV 记忆）。
- **提示词改动**：每个 `behaviors/*.toml` 仍能解析；`cmd_skills` 按 AGENTS.md 的联动表核对。
- **DV**：
  - opendan 热替换后，跑一次 UI 对话加一个 plan，看最后一次推理的 snapshot：头部、标题、重复内容、摘录。
  - P2-1：用 aicc 日志统计 UI run 的 cache 命中率，改动前后对比。
  - C-1：人为把 UI 的触发线调低，触发一次压缩，确认摘要正文非空，并看压缩后下一次推理的表现。
