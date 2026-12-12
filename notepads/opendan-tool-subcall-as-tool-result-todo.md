# 工具触发的子调用：调用方只看到一次工具调用 TODO

状态：2026-12-10 立项。owner 定 A、B、C、D 都做；§7 的 Q1–Q3 同日按建议定案。同日实施，提交为 2a8bc0bc6（未推送）；本机 Zone 已换上新镜像和新 Jarvis 包，V10 通过（§8.4）。实施记录和与方案不同的地方见 §8。

来源：
- 用 AICC Reader 看 lucy 12-09 的日志。`logs/aicc/aicc.58290.r20261209_235026_147855.log` 第 25412000 字节处的请求（会话 `ui-20261209-3`，23:13 那一轮）里，chat_route 看到的 try_analyze_user_intent 是 #81–#88 八条消息。
- 同一段的实时请求：`aicc.58290.r20261209_165553_456234.log` 第 4426–4472 行（15:48:30–15:49:23）。
- 设计依据：`design/opendan/xAgent.md` §3.5（fork 的分叉点）、§3.6（工具触发的子调用 T4）。

源码基线：buckyos `d4ab9bf24`。lib_opendan、llm_context 自 `6edd79aa2`（#828）以来没有改动。

涉及：
- `src/frame/lib_opendan`：runner 的 hook、outcome、live、history、tools，以及 worklog 协议。
- `src/frame/llm_context`：两个纯函数。
- `src/apps/jarvis_agent` 的三个 behavior。
- 设计文档、worklog schema。

不改 AICC，不迁移存量会话。

## 0. 要解决的事

chat_route 看 try_analyze_user_intent 应该就是一次工具调用：

```
assistant  tool_use try_analyze_user_intent (call X)
tool       X → 分析结果（含 <clarifications>）
assistant  {"reply": …}
```

现在是这样（23:13 那一轮的重建历史）：

| # | 角色 | 内容 | 字节 |
|---|---|---|---|
| 81 | assistant | tool_use try_analyze_user_intent | |
| 82 | tool | “Sub context `analyze_intent` is registered. It starts when this context stops acting …” | 296 |
| 83 | assistant | 一整条 JSON 回复：“能查的我已经查了，先说今晚的情况：…” | 1340 |
| 84 | user | `[outcome suspended → analyze_intent]` `[outcome process_done]` | 61 |
| 85 | user | `<context_switch to="chat_route"/>` `<process_result … call_id="X">…` 和背景 | 5159 |
| 86 | assistant | 回复，JSON 字符串里有裸换行 | 1185 |
| 87 | user | “Your reply does not meet the required format …”，附整份 schema | 1566 |
| 88 | assistant | 和 #86 同样的回复，这次合格 | 1191 |

问题不只是顺序：

1. **#83 没有发给 lucy，却留在历史里。**
   - 模型以为自己已经说过这段话。
   - 只在 #83 里出现的内容（Yearbook、YOSEMITE 各有 2 条待办，“先不用建画布”），lucy 从没看到。
2. **每次调用多一次推理。** 这一段父会话推理了 4 次，#83、#86 两次是白花的。
3. **历史里一直带着噪音。** #83、#84、#86、#87 共约 4 KB，之后每次请求都带着，直到压缩。
4. **形态别扭。**
   - 工具结果永远是“已登记”，真正的结果作为用户消息回来，要模型自己按 call_id 配对。
   - `<context_switch to="chat_route"/>` 对父会话没有意义，它从来没离开过。

## 1. 现状（按基线核对）

### 1.1 登记，然后要模型“停止行动”

- 工具只登记，不执行：`BehaviorTool::call` 返回占位文字（`runner/tools.rs:543`）。`register_sub_call` 把 `ChildCall` 记进 run.json 的 `host.extra.sub_call`（`tools.rs:132-165`）。
- 这一段要等模型再推理一次、给出不带工具调用的回复才结束。UI 会话的规则是“最后一条消息就是给用户的 JSON”，所以这次推理写出的是一整条回复。
- `interpret_outcome` 的 `Done` 分支先 `apply_ui_reply`（`outcome.rs:753`），然后看到 `sub_call`，把 `Next` 整个换成 `Switch`（`outcome.rs:760`）。`answer`、`topic` 都扔掉，这条回复不发出。
  - 但它已经作为 `AssistantMessage` 写进 worklog。
  - 如果回复带了 `artifacts`，`apply_ui_reply` 已经先存过了。
- 实时快照里 #83 也在：分叉的子分支看到了它（4432 行的请求），父返回后的请求也带着它（4464 行）。

### 1.2 分叉点

- `fork_snapshot`（`llm_context/src/context_derive.rs:207`）在父的批次已经配对时，取父的整段历史，所以 #83 也进了分支。
- 父的批次还开着时，分叉点会退到这批调用之前；但工具触发的交接总在这一段结束之后发生，走不到那条路。

### 1.3 返回

- 子 run 以 `ProcessDone` 结束时，在同一次提交里做三件事（`outcome.rs:1542-1578`）：调用方的帧出栈；`live_run` 指回调用方；写入 `internal_continuation` 和带 `call_id` 的 `process_result`。
- drive 因为 `internal_continuation` 选 `on_context_switch` 批次（`drive.rs:1866-1871`）。assembler 把 `<context_switch>`、`<process_result>`、`<clarifications>` 拼在背景和选中的输入前面（`assembler.rs:557-592`、`:680`），作为一条用户消息注入。
- 调用方快照里 X 的工具结果仍是占位文字。

### 1.4 重建历史

- UI 会话每个 Turn 新开 run，历史从 worklog 重建。证据：21:54 那轮请求（`aicc.58290.r20261209_221118_852450.log` 第 2146 行）里已有 #84 的 outcome 行，也没有思考块。
- 所以 #83、#86、#87 在之后每个 Turn 都会出现，直到压缩。
- `Render::entry`（`history.rs:743` 起）的处理：
  - `ActionResult` 按 call_id 和前面的调用配对。
  - `Outcome` 除 `done/wait/message/context_rewritten` 外都渲染成 `[outcome …]` 行（`history.rs:867-893`）。
  - 返回了的子 run 的记录被 `ReturnedChildren` 隐藏（`history.rs:532-585`）。
- 实时快照里没有 #84 这一行，重建后才有：两者的前缀不一样。

### 1.5 格式纠错

- `finish_done` 校验失败时，把失败的回复和纠错消息都放进 `accumulated`，注释写明“the failed reply stays in the transcript”（`llm_context/src/context_loop.rs:1439`）。
- 纠错消息由 `repair_message` 生成（`context_loop.rs:2603`），以 “Your reply does not meet the required format” 开头。
- flush 时它变成一条普通的 `UserMessage`（`runner/flush.rs:345`），重建时照常渲染。宿主的 `<<budget>>` 行已经在 flush 时过滤（`flush.rs:344`），可以作为参照。

### 1.6 使用方

- 工具触发的子调用现在只有 Jarvis 的 `chat_route`、`groupchat_route`（白名单 `behavior:analyze_intent`）在用，都是 function call 循环。
- 通用的 `call_behavior` 不在任何 behavior 的白名单里。
- behavior（XML）循环里的工具触发调用没有使用方。

## 2. 方案

### 2.1 目标形态

调用方（父）：

```
… 父历史
assistant  tool_use X（同批可以有别的调用）
tool       其它调用的结果
tool       X → 分析结果 + <clarifications>
assistant  回复
```

fork 分支（子）：

```
… 父历史（与上面同一前缀，到 tool_use X 和这批的结果为止）
tool       X → 占位文字（只有分支看得到，见 §7 Q3）
user       on_context_switch 交接批次：<intent_analysis> … <sub_task>（和现在一样）
…
```

两边共享到 tool_use X 为止的前缀；父在返回之前从没发送过占位文字，所以替换它不会让任何已发出的前缀失效。

### 2.2 A：宿主在推理边界停下这一段，不再要模型“停止行动”

- `SessionCheckpointHook::boundary`（`hook.rs:82-125`）在推理之前检查 `self.run.sub_call()`。有登记的调用，就用新原因 `SUB_CALL_REASON` 中断。
  - 先后：stop、turn stop、pause 优先；子调用排在 lifetime 和“消息到达”之前。消息留在队列里，调用返回后按现在的规则读。
- `interpret_outcome` 的 `Interrupted` 分支：原因是 `SUB_CALL_REASON` 且 `sub_call` 还在，就和 `outcome.rs:760` 一样交接（`Switch`，run 状态 `Paused`）。
- `outcome.rs:760` 的 `Done` 路径留作兜底（钩子没装上的执行方），但把 `sub_call` 的判断挪到 `apply_ui_reply` 之前：被交接丢弃的回复不存附件。
- 同一批里既有子调用又有最终报告（兼容模式的 `submit_reply`）时，按现在 `Done` 路径的规则（子调用优先），补一个测试把它固定下来。（实施时核对：是回复优先，见 §8.2 第 3 条。）
- 占位文字（`tools.rs:543`）和 `call_behavior` 的说明（`tools.rs:459`）不再说“stop acting”“comes back as input”：调用的结果就是子 context 的结果。

崩溃恢复不用另做：批次结果已经检查点过，重开后的第一个推理边界会再次停下并交接。

### 2.3 B：结果写回这次调用的工具结果（function call 循环里的工具触发调用）

返回的提交（`outcome.rs:1542`）：调用方帧出栈、写 `process_result`（带 `call_id`）照旧，但工具触发且调用方是 function call 循环时：

- **不设** `internal_continuation`，改设 `resume_run = true`（暂停后恢复用的就是这个位，`drive.rs:2066`）。
- 返回时不再有交接批次：没有 `<context_switch>`，也不刷新背景（§7 Q2）。

打开调用方 run 时（`live.rs:925` 的 `returned`，在 `LLMContext::resume` 之前）（实施时挪到了返回的提交里，见 §8.2 第 1 条）：

1. **替换工具结果。** 把快照里 X 的工具结果替换成返回的结果。
   - 用 llm_context 的新纯函数 `replace_tool_result(snapshot, call_id, content, is_error)`。
   - 只在 X 属于最后一批、这批之后没有消息时才替换，否则报错不动。A 保证了这一点。
2. **写快照。** 替换后的快照写检查点。
3. **一次提交。** 追加 worklog `ActionResult { run_id: 调用方, call_id: X, status, result }`，并清掉 `process_result`。
4. **继续推理。** run 直接推理，和一批工具结果回来之后一样。

结果的内容：

- 正文：`submission_text` 的结果（压缩的 JSON，过长时带 `read-session --turn` 的指引），没有 submission 时用 `result`。
- 后面跟 `clarifications_text`。这两个函数在 `assembler.rs`，都已存在。
- `status = failed` 时 `is_error = true`；`needs_user_input` 时在正文第一行写明。

崩溃恢复：

- 第 2 步之前或之后崩溃，`process_result` 还在。重开时再替换一次，内容相同，是幂等的。
- 第 3 步的提交只做一次，所以 `ActionResult` 只写一次。
- `reconcile.rs:210` 返回后清 `sub_call` 的逻辑不变。

#828 的配合：

- Turn 被停、调用不返回时（`unwind_calls`，`live.rs:1553`；`reconcile.rs:44` 的修复路径），给每个被结束的工具触发调用追加一条收尾的 `ActionResult`：`status = error`，正文写“调用随 Turn 结束，没有返回结果”。
- 调用方 run 随后被丢弃，下一个 Turn 从 worklog 重建时，X 有配对的结果。

历史重建：

- 同一 run、同一 call_id 的后一条 `ActionResult` 替换前一条已渲染的结果（只换内容和 `is_error`）。
- 存量 worklog 没有第二条，照旧渲染。

不变的：

- T2（`next_behavior` 触发）仍走 `<process_result>` 交接批次。
- behavior 循环里的工具触发调用也照旧（没有使用方）。
- 子分支一侧照旧：分叉、交接批次、`<sub_task>`。

提示词：

- `chat_route.toml`、`groupchat_route.toml` 里“in `<clarifications>` after `<process_result>`”改为结果后面的 `<clarifications>`。
- `analyze_intent.toml:155-158` 的注释同步改。
- 改完要重新打 Jarvis 包。

### 2.4 C：重建历史时不渲染工具触发调用的 outcome 行

- **给 outcome 加 `call_id`。** worklog `Outcome` 加可选字段 `call_id`（serde default，旧记录照常解析），工具触发时填上：
  - 调用方的 `suspended`：`suspend_run`，取 `ChildCall` 的 `CallTrigger::Tool`。
  - 子的 `process_done`：返回提交时，取出栈帧的 trigger。
  - `process_ended`：取 `unwind_calls` 结束的帧。
- **不渲染这三行。** `Outcome` 带 `call_id` 时，`Render::entry` 不渲染它，也不走 `done_report`：结果已经在工具结果里了。
- **不变的。** T2 的行和 `settle_done_report` 的兜底不变；存量记录没有 `call_id`，照旧。
- **子分支的记录照旧隐藏。** `ReturnedChildren` 按子 run 的 id 隐藏它的记录，不受影响。

### 2.5 D：格式纠错成功后，后续历史里折叠失败稿和纠错消息

- **认出纠错消息。** llm_context 导出 `is_repair_message(text)`，用 `repair_message` 的固定开头判断。纠错消息后面接的兼容模式提示不影响判断。
- **重建时跳过。** `Render` 遇到纠错消息时，不渲染它，并去掉它前面那条不带工具调用的助手回复。
  - 每一对（被拒的回复、纠错消息）都这样处理，最后一次尝试总会留下，不管它合格与否；不合格时后面还有 `[outcome error: …]`。
- **worklog 照旧全记**，供审计和 read-session 用。read-session 的摘要本来就过滤纠错文字（`api.rs:885`）。
- **压缩走同一个 `Render`**（`history.rs:1023`），规则一并生效。
- **同一 run 内不折叠。** 修复本来就在 Turn 的最后一次回复上，UI 会话的 run 随 Turn 结束，之后都是重建。（实施时核对：下一个 Turn 也可能沿用上一个 run 的消息，那条路径同样折叠，见 §8.2 第 5 条。）

## 3. 任务

| # | 内容 | 位置 |
|---|---|---|
| T1 | A：边界停段、新中断原因、`Interrupted` 分支交接；`Done` 兜底挪到 `apply_ui_reply` 之前；同批 `submit_reply` 的测试 | `runner/hook.rs`、`runner/outcome.rs` |
| T2 | 占位文字和 `call_behavior` 说明 | `runner/tools.rs:459`、`:543` |
| T3 | `replace_tool_result`、`is_repair_message` 两个纯函数和单元测试 | `llm_context/src/context_derive.rs`（或 `state.rs`）、`context_loop.rs` |
| T4 | B 的返回：提交时设 `resume_run` 而不是 `internal_continuation`；打开调用方时替换、写检查点、追加 `ActionResult`、清 `process_result` | `runner/outcome.rs:1542`、`runner/live.rs:925` 附近、`runner/drive.rs` |
| T5 | #828 收尾结果：`unwind_calls` 的两个调用点给工具触发调用追加 `ActionResult` | `runner/outcome.rs:1457` 附近、`runner/reconcile.rs:44` |
| T6 | worklog `Outcome.call_id`：协议、三个写入点、schema | `protocol/worklog.rs:229`、`runner/live.rs`、`runner/outcome.rs`、`test/opendan/schema/worklog_entry.schema.json` |
| T7 | `Render`：后一条 `ActionResult` 替换前一条；带 `call_id` 的 outcome 不渲染；纠错对折叠；§7 Q1 | `runner/history.rs` |
| T8 | Jarvis 提示词两处和注释一处 | `src/apps/jarvis_agent/agent/behaviors/` |
| T9 | 设计文档 | xAgent.md §3.5（分叉点不再含“停止行动”的回复）、§3.6（做法、流程 1–5、与 T2 的关系）和第 171、523、1134、1192 行的表；`Session Directory Protocol.md` 第 225、241、432–439 行；`Session Input Protocol.md` 第 229 行；`design/sdk/OpenDAN_Agent_Dev_Guide.md` 第 149 行 |
| T10 | 改现有测试 | `lib_opendan/tests/` 的 `ui_chat.rs`（`uncompressed_chat_keeps_fork_results_without_the_child_transcript` 现在断言 “registered” 和 `<process_result`）、`context_switch.rs`、`crash.rs`、`report.rs`、`report_stop.rs`、`session_control.rs`（#828）、`notify.rs`、`work_simple_async.rs`、`goal_replay.rs`；`opendan/tests/loader.rs`；fixture `12_fork_child_live` 如受影响 |

## 4. 验收

| # | 场景 | 通过条件 |
|---|---|---|
| V1 | 脚本 LLM，UI 会话调用 try_analyze_user_intent，子分支返回 | 父推理 2 次（调用、回复）。父返回后的请求末尾是 tool_use X、X 的结果（含子的结果和 `<clarifications>`）。请求里没有 `registered`、`<context_switch`、`<process_result`，这批之后、结果之前没有别的消息。给用户的消息只有最后一条 |
| V2 | 同上，看子分支的第一个请求 | 前缀到 tool_use X 和这批结果为止与父相同，后面是占位结果和交接批次 |
| V3 | 下一个 Turn（新 run，从 worklog 重建） | 形态与 V1 的实时快照一致；没有 `[outcome suspended`、`[outcome process_done` 行 |
| V4 | X 和 `read` 同批 | 两个结果都在，`read` 的结果照常 |
| V5 | 崩溃点：批次后、边界前；返回提交后；替换并写检查点后、提交前 | 恢复后结果只交回一次，worklog 只有一条最终的 `ActionResult` |
| V6 | #828：在子分支里停 Turn | 下一个 Turn 的历史里 X 配着收尾的错误结果，会话照常响应新消息 |
| V7 | 纠错：失败、纠错、合格；以及两次都失败 | 下一个 Turn 只看到合格的那条；两次都失败时看到最后一次和 `[outcome error`。worklog 里三条都在 |
| V8 | 存量 worklog（按 lucy 这一段的形态做 fixture） | 照旧渲染；§7 Q1 定了以后按定的处理 |
| V9 | T2 和 behavior 循环 | 现有 `context_switch.rs` 测试不变地通过 |
| V10 | 本机 Zone，Jarvis 真实模型：发一个会触发 try_analyze_user_intent 的请求 | 用 AICC Reader 看日志，形态同 V1；MessageHub 里只有一条回复；第二天的新 Turn 形态同 V3 |

测试命令：`cargo test -p llm_context`、`-p libopendan`、`-p opendan`。plan_simple_async 等已知并发不稳的目标要用 `--test-threads=1`。

## 5. 不做（以及不加的机制）

- **不让工具在调用里同步跑子 context。** xAgent §3.6 否决它的三条理由（串行约束、崩溃丢失、要拿 Runner 句柄）仍然成立。
- **不给 llm_context 加“延迟结果”的调用状态。** 占位结果照常配对，返回时由宿主在快照尾部替换一次；A 保证这个尾部从没发出过。
- **不在分支一侧把交接内容塞进 X 的工具结果**（§7 Q3）。
- **T2 和 behavior 循环里的工具触发调用不改。**
- **不迁移存量 worklog。**
- **不在同一 run 里折叠纠错对。** 保留中的多 Turn Work run 会带着它直到 run 结束。

## 6. 顺带发现，不在本 TODO

- **#86 失败的原因。** JSON 字符串里有裸换行。请求带了 `response_format: json_schema`，但 SN 上的 deepseek-v4.1-flash 显然没有强制执行；AICC 有没有把格式要求原样转给它，没核实。
- **墙钟预算可能吞掉登记的调用。** 墙钟预算在钩子之前检查（`context_loop.rs:399`）：如果预算恰好在登记了调用的那个边界用完，这一段以 BudgetExhausted 结束，登记的调用被丢掉。现在就是这样，A 不改变它。

## 7. 裁决（2026-12-10 owner：都按建议）

**Q1　存量里被交接丢弃的回复（#83 这种）要不要在重建时隐藏？**

- 规则可以写死：function call 循环里，紧挨在同一 run 的 `suspended` 之前、不带工具调用的助手消息，就是被交接丢弃、没有发出去的回复，不渲染。
- 做了 A 之后，新数据里只有 `Done` 兜底路径还会产生这种形态，而它同样没有发出去，所以这条规则对新旧数据都成立。
- lucy 的 `ui-20261209-3` 这类长期会话在压缩之前会一直带着这些回复。

建议：做。

> owner：按建议，做。

**Q2　返回时不带交接批次，背景不刷新，可以吗？**

- 现在返回的批次带 `<<background_context>>`（当时的时间、刚建的 `work-20261209-5: running`）。
- B 之后，结果和任何工具结果一样直接回来，背景在下一批输入时才刷新。另一种做法是在工具结果后面再跟一条只有背景的用户消息，但形态就不再是“调用、结果、回复”。
- 分析结果里已经写了它建了什么（`work.session_id` 等），时间也不影响这次回复。

建议：不带。

> owner：按建议，不带。

**Q3　分支一侧怎样开场？**

- (a) 保留 X 的占位结果，后面跟交接批次的用户消息（§2.1 的写法）。分叉不用改，`fork_snapshot`“不往前缀里补东西”的规则不变。占位文字只给分支看，写成“在分支里运行，指示见下一条”即可。
- (b) 把交接批次的内容直接放进分支里 X 的工具结果。少一条消息，但交接批次要换一种放法，`fork_snapshot` 或 drive 都得改。

建议：(a)。

> owner：按建议，(a)。

## 8. 实施记录（2026-12-10）

未提交、未部署。源码基线 `d4ab9bf24`。

### 8.1 改动

| # | 改了什么 | 位置 |
|---|---|---|
| T1 | A：钩子在这批之后的推理边界以 `SUB_CALL_REASON`（`a sub context was called`）中断；先后是 stop、Turn 停止、暂停、子调用、lifetime、消息；交接时不注入预算行。`Interrupted` 分支交接（`Switch`，run `Paused`）。`Done` 兜底把子调用的判断挪到 `apply_ui_reply`、`settle_yield`、`hold_for_children`、`keep_while_running` 之前 | `runner/hook.rs`、`runner/outcome.rs` |
| T2 | 占位：worklog 里的结果是 “sub context \`B\` runs this call”，模型看到的是 “This call runs as sub context \`B\`, from here on; its instructions follow.”。`call_behavior` 说明、同批第二次调用的拒绝文字 | `runner/tools.rs` |
| T3 | `replace_tool_result`（behavior 模式、有续接或挂起、调用不在最后一批、这批之后有非 Tool 消息、没有这次调用的结果时都拒绝；幂等）、`is_repair_message`，单元测试 | `llm_context/src/context_derive.rs`、`context_loop.rs`、`lib.rs`、`tests/reply_contract.rs` |
| T4 | B：返回的提交里先替换调用方快照的占位结果并写检查点（`answer_call`），追加同一调用的 `ActionResult`，设 `resume_run`；替换不了时照旧写 `process_result`、走交接批次。结果正文 `call_result_text`（非 ok 时第一行 `status: …`，再接 submission 或结果，最后是 `<clarifications>`；failed 时 `is_error`） | `runner/outcome.rs` 的 `commit_run_end`、`runner/live.rs`、`runner/assembler.rs` |
| T5 | #828 收尾结果 `ended_call_result`：`commit_run_end` 和 `reconcile.rs` 的修复路径都追加 | `runner/live.rs`、`runner/outcome.rs`、`runner/reconcile.rs` |
| T6 | worklog `Outcome.call_id`：`suspended`、`process_done`、`process_ended`（含内层帧）填写，其余写点为 `None`；`ChildCall::tool_call_id` | `protocol/worklog.rs`、`protocol/state.rs`、`runner/{live,outcome,drive}.rs`；schema 两个文件 |
| T7 | 重建规则 `left_out`：同一 run、同一调用后来的结果显示在先前的位置；带 `call_id` 的 outcome 不渲染；纠错消息和它前面不带调用的回复不渲染；紧挨同一 run 的 `suspended` 之前、不带调用的回复不渲染（Q1）。UI 会话沿用上一个 run 的消息时也去掉纠错对（`without_repairs`） | `runner/history.rs` |
| T8 | `chat_route.toml`、`groupchat_route.toml`、`analyze_intent.toml` 的注释 | `src/apps/jarvis_agent/agent/behaviors/` |
| T9 | xAgent.md §3.5、§3.6 及表格和验收项 E20、回复契约一段；Session Directory Protocol 的 `process_result`、Turn 表、触发表、子 context 规则、worklog `outcome` 与历史重建、提交顺序；Dev Guide 第 149 行。Session Input Protocol 第 229 行仍然成立（T2 和 behavior 循环还有 `<process_result>`），没改 | `design/` |
| T10 | 见 §8.3 | `lib_opendan/tests/` |

### 8.2 与方案不同的地方（请 owner 过目）

1. **B 的替换放在返回的提交里，不在打开调用方 run 时。** drive 在打开 run 之前就按 `internal_continuation` 装好交接批次（`drive.rs` 约 1866–2066 行），打开时再替换已经晚了。现在的顺序：替换调用方快照并写检查点（重做时内容相同，幂等）→ 追加 worklog（含 `ActionResult`）→ 提交 state（`resume_run = true`，不设 `internal_continuation`，不写 `process_result`）。drive 看到 `resume_run` 就让调用方 run 不带输入接着推理。
2. **A 在 behavior 循环里同样生效。** 停段在检查点钩子里做，behavior 循环的钩子在 Step 边界调用，带 `call_behavior` 的 Step 之后不再多推理一步；结果仍以 `<process_result>` 交回。§5 原写“behavior 循环里的工具触发调用不改”，没有为它加特判：没有使用方，一条规则更少机制。`context_switch.rs` 的 behavior 测试相应少一步，V9 对它不再是“不变地通过”。
3. **同批 `submit_reply`：回复优先。** §2.2 原写“子调用优先”，核对后不对：被接受的回复调用 `finish`，本段以 `Settled` 结束，不进 `Done` 分支。现在（没改）：回复发出，Turn 结束，子调用不启动。测试 `ui_chat.rs` 的 `a_reply_in_the_batch_of_a_sub_call_ends_the_turn`。
4. **没启动的子调用随 run 结束收尾（新增）。** 登记了调用、交接之前 run 就结束了（边界上 stop、Turn 停止优先；墙钟预算在钩子之前用完，§6；第 3 条的回复），以前占位结果一直留着，下一个 Turn 看到“子 context 运行这次调用”却没有结果。现在 run 结束时把快照里的占位结果换成 `CALL_ENDED_WITH_TURN`（“This call's sub context ended with the Turn (stopped, out of budget or failed) without returning: there is no result.”，`is_error`），写进 worklog 的就是它。#828 的收尾结果用同一句。
5. **D 也作用于沿用上一个 run 消息的路径。** §2.5 原写“之后都是重建”，不准确：`build_chat_history` 在 prompt cache 还热、装得下时直接沿用上一个 run 的消息。这条路径也去掉纠错对，代价是这一次请求在纠错对处断开缓存前缀（和现在过滤预算行一样）。Q1 的规则没有加到这条路径：A 之后新数据不再有这种回复，旧数据隔一段时间就走重建。
6. **新增故障点** `boundary:after_checkpoint`（钩子写完这批结果的检查点之后），`crash.rs` 用它测“批次后、边界前”。
7. **schema 只补本次的字段。** `test/opendan/schema/` 的生成结果本来就落后代码（如 todo_list 的 `model`、action_result 的 dedup 字段），没有顺带刷新。
8. **#828 “交接之后、分析开始之前停”这个场景没有了。** A 之后交接和子 run 开始之间没有推理，`session_control.rs` 的 `BeforeAnalysis` 改成“停止和调用同一批到达”：Turn 在交接之前停止，outcome 只有 `stopped`；调用要么被停止取消（`[cancelled, result unknown]`），要么得到第 4 条的收尾结果，取决于停止在批次中还是边界上被读到。

### 8.3 验证

测试改动：

- 改断言：`context_switch.rs` 四个、`crash.rs` 的 `sub_context_call_survives_a_crash_at_every_stage`（崩溃点改为：批次后边界前、交接检查点后、子分支交接批次后、返回的 flush 后、返回提交后）、`notify.rs` 的意图分析、`report.rs`、`report_stop.rs`、`session_control.rs` 的三个 #828 场景、`ui_chat.rs` 的 fork 结果、`work_simple_async.rs` 的子 context 超时、`l1.rs` 两处构造补 `call_id`。
- 新增：`l1.rs` 的 `a_tool_triggered_sub_call_rebuilds_as_one_call_and_its_result`（V3）、`dropped_and_rejected_replies_stay_out_of_the_rebuilt_history`（V7、V8、Q1）；`ui_chat.rs` 的 `a_reply_in_the_batch_of_a_sub_call_ends_the_turn`，`structured_reply_repair_delivers_only_the_answer` 加了下一个 Turn（V7，沿用路径）；llm_context 的两个单元测试。

V1–V9 对应：V1 `ui_chat` fork 结果、`context_switch` 第一个；V2 同上（分支请求）；V3 `context_switch` 重建、`l1`；V4 `context_switch` 第一个（同批 shell）；V5 `crash.rs`；V6 `session_control.rs`；V7 `ui_chat`、`l1`；V8 `l1`；V9 `context_switch.rs` 其余、`crash.rs` 的 switch 场景。

结果（在 `src/` 下）：

- `cargo test -p llm_context -p libopendan -p opendan --no-fail-fast -- --test-threads=1`：63 个目标，959 个通过，2 个失败，66 个忽略。失败的两个与本次无关，各自单跑都通过：libopendan `state::registry::id_tests::concurrent_reservations_share_a_counter_and_reuse_the_same_key`（会话 id 锁 Busy），opendan `browser::screen_tests::what_pages_show_outside_themselves_is_asked_of_the_screen`（浏览器事件时序）。跑的时候机器负载很高（load 40 以上）。
- 第一轮并发跑时，plan_simple_async、runtimes、session_runtime、turn_task 也有失败，单线程重跑全部通过。
- Jarvis 的 `behaviors/*.toml` 都能解析。

未做：`goal_replay.rs` 等真实模型样例没跑。

### 8.4 V10（本机 Zone，真实模型）

2026-12-10 做。

部署：
- 用 `./build_aios --local-test` 构建 `local/aios-test`，代码是 HEAD 87de007d6（含 2a8bc0bc6）。
- `buckyos-build.py -s jarvis_agent` 重新打包，只把 pikg 换进 `/opt/buckyos/data/cache/`。
- 没有跑 `start.py`，别的服务没动。

本机 Zone 自 12-07 `--all` 以后 system config 里一个 Agent 也没有（`agents` 为空），所以用 Jarvis 模板新建了测试 Agent `subcalldv`（`did:web:subcalldv.test.buckyos.io`），旧的 `jarvis.test.buckyos.io` 目录没碰。

会话：`ui-20261211-3`，MessageHub 会话名 `v10-subcall`，模型 gpt-6.2-sol（codex-proxy）。

| 项 | 结果 |
|---|---|
| V1 | 请求是“写个 Python 脚本生成 1–200 的质数，存成 primes.txt 发给我”，父推理 2 次。返回后的请求是 system、user、tool_use X、X 的结果（分析的完整结果，`work_created`），后面没有别的消息。没有 `registered`、`<context_switch`、`<process_result`。分析没问问题，所以没有 `<clarifications>`，符合设计 |
| V2 | 分支第一个请求是：同样的前缀、tool_use X、占位结果、交接消息 |
| worklog | 占位 `action_result`、`suspended` Outcome、`process_done` Outcome 和最终 `action_result` 带的是同一个 call_id |
| MessageHub | 占位“收到，开始处理…”之后，这个请求只有一条回复。约 40 秒后工作完成，这是另一个 Turn，单独回一条，带 primes.txt 附件 |
| 第 2 个 Turn（热） | 复用快照：V1 形态 + 回复 + `finished` 事件 |
| V3 | 空闲 61 分钟后发第 3 个 Turn，Agent 日志里 `cache_cold: true`，历史从 worklog 重建。前 6 条与热路径逐字节相同，没有 `[outcome suspended`、`[outcome process_done` 行；只回一条（“最大的是 199。”） |

V3 唯一的差别是第 2 个 Turn 那个 shell 调用重建后没有 `provider_state`。这不是本次引入的：worklog 本来就不存 `provider_state`，热路径上更早 run 的调用也一样没有，第 2 个 Turn 里的 X 就已经不带了。

DV 脚本和日志形态摘要工具留在会话 scratchpad（会被清理）：用 devtest 登录，`agent.create` / `msg.post_send` / `msg.list_session`；`shape.py` 复用 `src/read_aicc_log.py` 的解析。
