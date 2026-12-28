# AICC 跨来源回放时历史重复发送 TODO

状态：2026-12-10 立项；同日按 §3 实施，未提交、未部署。Q1 按建议做（丢弃），Q2、Q3 不在本次范围，仍待 owner。实施记录见 §8。

来源：
- 用 AICC Reader 查看 lucy 12-09 的 AICC 日志。`logs/aicc/aicc.58290.r20261209_165553_456234.log` 第 772686 字节处的 `aicc.llm.input`（task `t-422dd4f8098045c69b6e3e16870a8979`）里，助手消息的 content 有 4 项，而普通消息只有 1 项。
- 设计依据：`design/aicc/aicc_api设计.md` 第 649 行（thinking 的来源与过滤）、第 869 行（ProviderState 回放与三档降级）；`notepads/done/llm-context-thinking-block-todo.md`（thinking 统一在编码入口过滤）。

源码基线：buckyos `6edd79aa2`。protocol 目录最后一次改动是 `cbd8bbc4f`。

涉及：只改 buckyos 的 `src/frame/aicc` 和 `design/aicc/aicc_api设计.md`。不改 `AiContent` 的格式，存量会话历史不用迁移。

## 0. 要解决的事

日志里的 4 项不是重复发送。对这条请求，同来源回放时每轮历史只发一次（§1.3）。

但会话中途换了来源（模型、Provider 实例或 API 类型变了），同一份历史会有两种多发：

1. **回复正文发两遍。** 一次来自规范的 `text` 块，一次来自原生项降级出的文字，前面带 `Prior openai provider state, degraded to text:`。
2. **之前的推理变成助手说过的话。** 推理被降级成可见文字发给新模型，而设计规定其它来源的 `thinking` 要静默丢弃（第 649 行）。

每轮请求都会带上全部历史，所以一段长回复被重复后，之后每一轮都要为它多付一次 token，直到上下文被压缩。

lucy 这份日志一共 3068 次请求，都没有出现跨来源的回复项，所以这次还没真的浪费。只要会话中途换了来源，就会发生。

## 1. 现状（按基线核对）

### 1.1 一次回复在 AiMessage 里存成两套

decode 时，部分原生项会被拆成规范块，同时原生项本身也存一份 `provider_state`，供同来源时原样回放：

| 来源 API | 原生项 `type` | 拆出的规范块 | 位置 |
| --- | --- | --- | --- |
| OpenAI Responses 族 | `message` | 每个 `output_text` 拆成一个 `text`；`refusal` 和其它 part 各自另存一个 `provider_state` | `openai_responses.rs:1350`、`:1456-1472` |
| OpenAI Responses 族 | `reasoning` | `thinking`（summary 加 content） | `openai_responses.rs:1489-1521` |
| OpenAI Responses 族 | `function_call` | `tool_use` | `openai_responses.rs:1473-1488` |
| Gemini Interactions | `model_output` | 每个 part 单独解码 | `gemini.rs:2071-2088` |
| Gemini Interactions | `thought` | `thinking`（summary） | `gemini.rs:2089-2096`、`:2196` |
| Gemini Interactions | `function_call` | `tool_use` | 同上 |

另外几家不存两套：
- Gemini generateContent 存的是整个 `{role, parts}`，没有可提取文字的键。
- Claude Messages 的 text、tool_use、thinking 直接是规范块，只有其它块类型存 `provider_state`。
- Chat Completions 只把 refusal 存成 `provider_state`，它没有规范块。

这三家不受本问题影响。

所以 @772686 中带工具调用的助手消息是 `[thinking, provider_state:reasoning, tool_use, provider_state:function_call]`，纯文字回复是 `[text, provider_state:message]`。

### 1.2 编码：同来源只发一套，跨来源两套都发

判断来源用 `provider_state_is_native`（`provider_state.rs:121`），要求 `source` 四元组和目标四元组完全一致。

- **同来源。** 只回放原生项，规范块跳过，例如 `openai_responses.rs:888-933`。这符合第 869 行“替代其对应的 canonical 表示，不能重复发送”。
- **跨来源。**
  1. 编码入口（`adapter.rs:1355`、`:1510`）先用 `drop_foreign_thinking`（`provider_state.rs:91`）去掉其它来源的 `thinking`。
  2. 剩下的规范块照常编码。
  3. 每个 `provider_state` 再交给 `foreign_provider_state_text`（`provider_state.rs:128`）。它在 `text`、`summary`、`refusal`、`content`、`output_text` 这几个键下递归收集文字，有文字就加前缀，降级成一段普通文字。

  第 3 步不检查这个原生项是否已经拆出过规范块：
  - `message` 和 `model_output` 收集到的正是 `text` 块里已有的正文，正文就发了两遍。`message` 里的 refusal part 也会重复，因为它本身已另存一个 `provider_state`。
  - `reasoning` 和 `thought` 收集到推理文字。入口已经按规则丢掉了 `thinking`，同样的内容却从这条路以可见文字发了出去。

调用 `foreign_provider_state_text` 的地方共 7 处，6 个协议客户端都有：
- `openai_responses.rs:1002`
- `openai_chat_completions.rs:642`
- `claude_messages.rs:608`
- `gemini.rs:724`、`:842`
- `gemini_generate_content.rs:429`
- `aicc_krpc.rs:536`

因此 Responses 或 Gemini Interactions 产生的历史，发给任何一个其它来源都会重复。

什么情况下会跨来源：`source` 四元组是 `(provider_profile_id, adapter_type, origin_provider, origin_model)`，任何一项不同都算跨来源。例如：
- 会话中途换了模型；
- 同一模型换了 Provider 实例，比如官方和 OpenRouter；
- `runtime_failover` 或“不可用时”策略换到了备选。

### 1.3 实测

用 HEAD 的 Responses 编码器，对 @772686 记录的 request 编码了两次（在临时拷贝里跑，没有改仓库）：
- 一次用它真实的来源；
- 一次把历史的 `origin_model` 改成别的值，模拟换了模型。

| | 同来源（实际情况） | 跨来源（模拟） |
| --- | --- | --- |
| 日志记录的规范请求 | 94,228 B | 同左 |
| 实际发出的请求体 | 82,097 B，21 个 item | 83,872 B，21 个 item |
| 回复正文重复 | 0 处 | 2 处，共 2,223 B |
| 推理变成助手文字 | 0 处 | 5 处，共 2,221 B |

跨来源时，第 19 个 item 是一条 assistant message，里面有两段 `output_text`：
- 第一段是 `{"reply":"好，我把这套每日作业流程接手了…`；
- 第二段是 `Prior openai provider state, degraded to text:\n` 后面跟着同样的内容。

这次会话的回复都很短，所以多出来的只有 4 KB 左右。重复量和回复长度成正比。

### 1.4 和设计的出入

- **第 869 行**写了“可安全抽取公开文本时降级为普通文本”。这一档没有区分“这段文字是否已经由规范块发过”。
- **第 649 行**规定，其它来源或 unbound 的 `thinking` 静默丢弃，“不降级为文本或 `reasoning_content`”。这条规则是 thinking 块那次 TODO 加上的，只覆盖了 `thinking` 块，没有覆盖同一内容的原生项 `reasoning` 和 `thought`。

## 2. 方案

### 2.1 规则

原生项如果在 decode 时已经拆出了规范块，跨来源时就整个丢掉，不再降级成文字。规范块已经代表了它的内容；推理类原生项和 `thinking` 一样，不跨来源。

这样的类型只有 5 个：`message`、`reasoning`、`function_call`、`model_output`、`thought`。

- `function_call` 现在本来就降级不出文字。列进来是为了让规则完整，行为不变。
- 只按 `type` 判断，不看 `provider`。原因是 Provider 可以声明自己的命名空间，例如 `doubao`，`provider` 字段会变。其它几家存成 `provider_state` 的类型（Claude 的 `redacted_thinking`、`server_tool_use` 等，Chat Completions 的 `chat_completion_refusal`）不在这 5 个里，不会误伤。

丢掉的不会造成信息损失：
- `message` 和 `model_output` 的每个 part 都已经是独立的块。文字是 `text`；refusal 和不认识的 part 各自是 `provider_state`，仍按原来的三档规则降级。
- 唯一少掉的是推理文字。这正是第 649 行对 `thinking` 的要求（Q1）。

### 2.2 放在编码入口，不改各客户端

扩展现在的入口过滤 `drop_foreign_thinking`：去掉其它来源的 `thinking` 时，一并去掉其它来源、属于上面 5 个类型的 `provider_state`。函数改名为 `drop_foreign_replay_blocks`，`CodecInput::without_foreign_thinking` 同步改名。

这样做的原因：
- 一处改动，7 个调用点、6 个协议客户端都生效，客户端代码不动。
- 入口已经有“只剩被丢弃块的消息整条去掉”的处理。只含推理的助手消息（例如推理中途被截断）丢完之后不会留下空的 assistant 消息。如果改在 `foreign_provider_state_text` 里，Chat Completions、Claude、Gemini 会各自遇到空消息：Gemini 直接报 `has no representable steps`，Chat Completions 和 Claude 的上游会拒绝空助手消息。
- 过滤只取决于坐标和 `type`。发给同一目标的历史前缀在多次请求之间保持不变，不影响前缀缓存。

`foreign_provider_state_text` 本身不改。

### 2.3 设计文档

`design/aicc/aicc_api设计.md`：

- **第 649 行**，在 thinking 过滤那句后面补一句：与 `thinking` 对应的原生推理项（`reasoning`、`thought`）按同样规则过滤。
- **第 869 行**，把“foreign ProviderState 按三档策略处理”改成：

  > foreign ProviderState 中，decode 时已拆出规范块的原生项（`message`、`reasoning`、`function_call`、`model_output`、`thought`）在编码入口丢弃，由规范块代表；其余按三档策略处理……

## 3. 任务

1. `src/frame/aicc/src/protocol/provider_state.rs`：
   - `drop_foreign_thinking` 改名为 `drop_foreign_replay_blocks`，加上 §2.1 的类型表，并写注释说明为什么只按 `type` 判断；
   - `mod.rs:123` 的 re-export 和 `adapter.rs:335` 同步改名。
2. 单测（`provider_state.rs`）：
   - 跨来源的 5 个类型被丢弃；
   - 跨来源的 `refusal` 和不认识的类型仍保留，之后照常降级；
   - 同来源的 5 个类型保留；
   - 只剩被丢弃块的消息整条去掉；
   - 同一输入过滤两次，结果相同。
3. 编码级测试：
   - 用一份 Responses 产生的历史（正文、推理、工具调用各一轮）和一份 Gemini Interactions 产生的历史，分别经 registry 编码到 Responses、Chat Completions、Claude Messages、Gemini Interactions、generateContent、aicc-krpc 六个客户端，目标坐标都不同于历史来源；
   - 断言回复正文在请求体里只出现一次，请求体里没有推理文字。
4. 改现有测试：`aicc_krpc_tests.rs:515-538` 构造了一条只含其它来源 `reasoning` 的助手消息，并断言它被降级成文字。改后这条消息会被整条去掉。
   - 断言改成“被去掉”；
   - 原断言要验证的“跨来源降级成文字”，换成用 `refusal` 测。
5. 改设计文档（§2.3）。

## 4. 验收

1. `cargo test -p aicc` 全过。
2. 三组快照（wire、库存、发现）不变。wire 快照的历史只含同来源和 unbound 的 `thinking`，没有跨来源的 `provider_state`，所以应当一字不差。如有变化，先 dump 核对再说。
3. 用 §1.3 的方法重放 @772686：
   - 同来源请求体与改动前逐字节相同（82,097 B）；
   - 跨来源请求体中没有 `degraded to text`，正文各出现一次。
4. 真实 Zone DV 可选：同一会话先用一个 Responses 模型对话几轮，再换到 Chat Completions 或 Claude 的模型，确认上游正常返回。日志里记的是规范请求，看不到发出的内容，所以 DV 只验证“不出错”，“不重复”靠第 3 条。

## 5. 不做（以及不加的机制）

- 不在 decode 时给 `provider_state` 打“已有规范块”的标记。那样要改存储格式，存量历史也没有这个标记；固定的 5 个类型就够了。
- 不改同来源回放。
- 不改剩下那一档降级的前缀文字（`Prior … provider state, degraded to text:`）。
- 不做存量数据迁移。过滤在每次编码时做，旧历史自然生效。

## 6. 顺带发现，不在本 TODO

1. **同来源回放推理的成本。** 同来源时，`reasoning` 原生项按原样带着推理文字回放：@772686 有 5 段，每段 0.3–0.8 KB。SN（LiteLLM）转给 DeepSeek 时会不会把它们算进输入 token，本地查不到（Q2）。
2. **日志判断不了回放结果。** `aicc.llm.input` 记的是规范请求，`request_bytes` 也是规范请求的大小，没有记目标坐标。从日志判断不了每个 `provider_state` 是原样回放、被丢弃还是被降级。这次只能另写探针重放（Q3）。

## 7. 待 owner 裁决

| # | 问题 | 建议 | owner 答复 |
| --- | --- | --- | --- |
| Q1 | 跨来源时，推理原生项（`reasoning`、`thought`）也丢弃、不再降级成文字吗 | 丢弃。和第 649 行对 `thinking` 的规则一致。代价是换模型后，新模型看不到之前的推理；回复正文和工具调用都还在 | |
| Q2 | 同来源回放推理文字的 token 成本要不要查 | 单独查，不在本 TODO 改。办法：在 SN 上对同一请求带与不带 `reasoning` item 各发一次，比较 `usage.input_tokens`；或查 LiteLLM 的 Responses→Chat 转换是否把 `reasoning` 变成 `reasoning_content` | |
| Q3 | `aicc.llm.input` 要不要加目标 `state_coordinate` 字段 | 加。只多一个字段，AICC Reader 可以据此标出每个 `provider_state` 是原样回放、丢弃还是降级，以后不用写探针 | |

## 8. 实施记录（2026-12-10）

Q1 没有书面答复。owner 让直接修正，按建议实施：跨来源时推理原生项丢弃。

### 8.1 改动

- `src/frame/aicc/src/protocol/provider_state.rs`
  - `drop_foreign_thinking` 改名为 `drop_foreign_replay_blocks`。
  - 新增常量 `SPLIT_NATIVE_ITEM_TYPES`，列出 §2.1 的 5 个类型。注释写明了只按 `type` 判断的原因，以及其它客户端存的原生项为什么不受影响。
  - 跨来源时，除了 `thinking`，`value.type` 属于这 5 个类型的 `provider_state` 也去掉。只剩这些块的消息整条去掉，沿用原来的处理。
- `adapter.rs`：`CodecInput::without_foreign_thinking` 改名为 `without_foreign_replay_blocks`。`mod.rs` 的 re-export 同步改名。
- 7 个 `foreign_provider_state_text` 调用点和 `foreign_provider_state_text` 本身都没改。
- `design/aicc/aicc_api设计.md`：按 §2.3 改了两处。第 869 行那段另外写明：只按 `type` 判断；只剩这些项的消息整条去掉。

核对时另外确认了两件事：
- aicc-krpc 解码出的 `provider_state` 把上游状态包在 `aicc_upstream` 键下，顶层没有 `type`，不受过滤影响。它原来就降级不出文字，所以没有重复问题。
- Gemini `model_output` 的每个 part 都会解码成独立的块，不认识的 part 存成 `provider_state`。整个 `model_output` 丢掉不会丢内容。

### 8.2 测试

- `provider_state.rs` 新增单测 `drops_foreign_native_items_already_split_into_canonical_blocks`，覆盖 §3 第 2 条：
  - 跨来源时 5 个类型被丢弃，`provider` 用声明的命名空间 `doubao`；
  - `refusal`、`web_search_call`、`chat_completion_refusal`、`{role, parts}` 保留，保留下来的 `refusal` 照常降级；
  - 同来源时全部保留；
  - 只含 `reasoning` 和 `thought` 的消息整条去掉；
  - 过滤两次结果相同；
  - unbound 的同样被丢弃。
- 新文件 `protocol/foreign_replay_tests.rs`，覆盖 §3 第 3 条：
  - 历史用两家客户端真实 decode 出来，再按响应绑定来源。一份来自 Responses：推理加工具调用一轮，正文加 refusal 一轮。另一份来自 Gemini Interactions：thought 加工具调用一轮，model_output 一轮。
  - 编码到 Responses、Chat Completions、Claude Messages、Gemini Interactions、generateContent、aicc-krpc 六个客户端，目标坐标都和历史不同。
  - 断言：两段正文各出现一次；三段推理文字都不出现；refusal 只出现一次，`degraded to text` 只出现一次（就是 refusal 那段）；两个工具调用的参数都在。
  - 另有一个同来源用例，确认 `reasoning` 仍原样回放。
- `aicc_krpc_tests.rs` 的 `upstream_state_round_trips_through_the_downstream_block`，按 §3 第 4 条修改：
  - 跨来源降级改用 `refusal` 测；
  - 只含其它来源 `reasoning` 的消息改为断言整条去掉，`older` 不出现在请求里。
- 反向检查：临时关掉新加的 `provider_state` 过滤后，上面三个测试都失败；恢复后都通过。

### 8.3 验收（对照 §4）

1. `cargo test -p aicc`：1081 个全过。
2. 三组快照（wire、库存、发现）都通过，测试数据没有任何改动。
3. 按 §1.3 重建探针，重放 @772686，用 Responses 客户端编码。“改动前”的做法是：在同一份代码里临时关掉新加的过滤，因为本次的行为改动只有这一处。探针跑完已删除，没有留在仓库里。

   | | 改动前 | 改动后 |
   | --- | --- | --- |
   | 同来源请求体 | 82,099 B，21 个 item | 逐字节相同 |
   | 跨来源请求体 | 83,874 B，21 个 item，7 处 `degraded to text` | 78,859 B，16 个 item，0 处 |
   | 跨来源时“好，我把这套每日作业流程接手了”出现的次数 | 2 | 1 |

   - 跨来源少的 5 个 item，就是推理降级成的 5 条助手文字。
   - 字节数比 §1.3 多 2 B（82,099 对 82,097），原因是这次探针给 `provider_model_id` 填的值不同。前后两次用的是同一个探针，所以比较不受影响。
   - “刚才那条语音我这边听不了”改动后还出现 2 次：一次在 `submit_reply` 工具调用的参数里，一次在助手回复里，两次都是真实内容。
4. 真实 Zone DV（可选）：没做。
