# xllm：LLM Context

这篇讲 BuckyOS 怎样发起一次模型调用：xllm 这一层由哪些部分组成、和 AICC 是什么关系，以及它的核心抽象 LLM Context——一次调用的输入怎样由模板和数据构造出来，工具怎样被调用，结构化结果怎样约束，预算和上下文窗口不够时怎样处理。读者是想理解 Agent 运行机制的贡献者，以及要在自己的程序或网页里调用模型的开发者。读完以后，你应该能看懂一个 Agent 的 Behavior 配置和一份 `.llm_context` 配置，知道模型最终收到的是什么。

## xllm 是什么

xllm 是 BuckyOS 的 LLM 调用与上下文构造层。它的位置在 AICC 和 Agent 之间：

- 下面是 AICC（AI Compute Center），Zone 统一的 AI 调用入口，负责模型路由、Provider 和计费。AICC 只管“一次推理请求进去、一次回复出来”。
- 上面是 Agent。Agent 有长期身份、会话、记忆和目标，由 OpenDAN 运行（见 [xllm：Agent Runtime](xllm-agent-runtime.md)）。

中间缺的那一层是：把一件事的材料组装成提示词，让模型推理、调用工具、读到工具结果再推理，直到交出结果；中途被打断、进程崩溃或上下文装不下时，还能从保存的进度接着跑。xllm 提供的就是这一层。它不管会话、身份和长期状态，这些由调用它的宿主负责。

xllm 有 Rust 和 TypeScript 两个实现，语义相同：

| 部分 | 位置 | 做什么 |
| --- | --- | --- |
| `llm_context` | `src/frame/llm_context/` | LLM Context 本身：一次有界执行的循环、挂起与恢复、快照 |
| `agent_tool` 的 Runtime 层 | `src/frame/agent_tool/src/` | 模板引擎、工具与结果格式、长任务、XML 行为协议、执行环境（`runtime/`）、xllm SDK（`xllm.rs`） |
| xllm 命令行 | `src/frame/agent_tool/src/run_local_llm.rs` | `agent_tool xllm`：一次性任务的命令行入口 |
| TypeScript 版 | `buckyos-websdk` 仓库的 `src/xllm/` | `buckyos/xllm`：同一套任务语义，可在浏览器、Node 和 Deno 中运行 |

使用 xllm 的有三类宿主：

1. OpenDAN 的 Agent Session（`libopendan`）。每个会话的每一段推理都是一次 xllm 的“宿主装配的 run”：会话决定提示词和输入，xllm 负责执行。
2. 命令行 `agent_tool xllm`。给脚本和程序员用的一次性任务工具：每次从干净的上下文开始，做完输出结果就退出。
3. 网页和 Deno 程序，通过 websdk 的 `buckyos/xllm`。

### 和 AICC 的关系

xllm 通过 Provider 适配器调用模型。默认的 Provider 类型是 `buckyos`，即经过本 Zone 的 AICC：

- 模型写逻辑名（如 `llm.chat`、`llm.vision`）时，请求走 AICC 的 `helper.llm_chat`，由 AICC 按路由表选择实际模型。
- 模型写精确选择器（`model@provider` 或 `model:variant@provider`）时，请求走 `chat.completions.create`，AICC 不做逻辑路由。

另一种 Provider 类型是 `openai`，直接连接任意 OpenAI 兼容接口，不经过 BuckyOS。这让 xllm 在没有 Zone 的机器上也能使用。

xllm 不在循环里重试模型请求，也不自动换模型。模型服务暂时不可用时，run 停在一个可以恢复的位置：命令行的 run 以“暂停”结束（退出码 3），之后可以 `--resume`；Agent Session 由会话层退避后自动再推理（见 [xllm：Agent Runtime](xllm-agent-runtime.md)）。AICC 以结构化错误码拒绝的请求（用量限额用完、积分不足、资源不允许）原样成为一次失败，交给宿主告诉用户。

TypeScript 版的命名和 JSON 字段照抄 Rust：运行记录、快照、协议版本都相同（当前 RunRecord 版本 7、快照版本 6、运行时协议 `xllm/2`），两边的一致性由一组共享测试向量检验（Rust 的 `xllm_vectors` 生成并校验，websdk 消费同一组向量）。

## 为什么需要 LLM Context 这一层

业界常见的模型调用有两种粒度：

- `llm.complete(prompt) → text`：太低。每个调用方都要自己拼提示词、跑工具循环、管预算和重试，相当于每处都重写一个小型 Agent 运行时。
- `agent.sendMsg(session, msg)`：太重。一用就要带上长期会话、行为状态机、记忆和容器，调用方只想“跑一次模型加几个工具”也得全部接受。

LLM Context 是中间一层：进程粒度的 LLM 执行体。可以用操作系统的进程来理解它：

| 操作系统 | LLM Context |
| --- | --- |
| 进程控制块 | `LLMContext`：请求、运行中的状态、依赖 |
| 寄存器和栈 | `LLMContextState`：可以序列化的运行状态，保存为快照 |
| 主动让出 | `ContextLimitReached`：上下文快装不下，等宿主重写历史 |
| 外部中断 | 打断（interrupt）：从外部抢占正在进行的推理或工具 |
| 恢复运行 | `LLMContext::resume(snapshot, fill, deps)` |
| 被杀掉 | `BudgetExhausted`：token、时间、工具次数任一用完 |
| 退出 | `Done`、`Error` |

一个 LLM Context 对应“一次智能任务”，生命期短，不是 Agent 的整段会话。

### 瘦腰原则

`llm_context` 刻意做得很薄。进入它的公共类型的字段要同时满足两条：换成 Agent、工作流、一次性脚本或评测程序来调度都同样自然；底层换成任何一家模型或本地模型也同样自然。不满足的就放到上面一层（宿主）或下面一层（Provider 适配器、工具实现）。所以 `llm_context` 只做一件事：跑循环——推理、派发工具调用、把结果配对回历史、决定在哪里停下和怎样接着跑、何时保存快照。工具、结果格式、长任务、模板和 XML 协议在 `agent_tool` 的 Runtime 层；会话、Turn、输入、子会话在宿主。

另一条约束是“循环里没有等待”。工具交出去的长任务、子 context、用户的回答，都不在循环里等：一次 run 先停在一个干净的边界，宿主在循环外跟进，结果作为新的输入回来。

## 一次调用的输入由什么组成

一次 run 的不可变输入是 `LLMContextRequest`：

| 字段 | 含义 |
| --- | --- |
| `input` | 已经展开好的消息列表（system、历史、这一次的输入），消息类型直接用 AICC 的 `AiMessage` |
| `model_policy` | 模型、温度、单次回复的 token 上限 |
| `tool_policy` | 提供哪些工具、工具迭代额度、每轮最多几个调用 |
| `output` | 回复是普通文本，还是必须符合某个 JSON Schema |
| `budget` | token、时间、成本上限，上下文窗口和让出阈值 |
| `error_policy` | 连续出错几次后放弃 |

要注意的是：进入 LLM Context 时，`input` 已经是具体的消息。模板展开、记忆注入、手册装配都发生在宿主那一层，LLM Context 自己只物化一样东西——behavior 循环里的步骤历史（见下文）。所以“模型收到什么”这个问题，答案在宿主的装配逻辑里。下面分别看 Agent Session 和 xllm 命令行两种宿主。

## Agent Session 的上下文

Agent Session（会话）是 Agent 处理一件事的执行单元，详见 [Agent Session：AI OS 里的进程](agent-session.md)。会话的每一段推理由 `libopendan` 的 `SessionAssembler`（`src/frame/lib_opendan/src/runner/assembler.rs`）装配，分成三块。

### system：稳定的前缀

非 UI 会话的 system 按固定顺序组成，前两部分不能被应用的提示词替换：

1. 身份：Agent 根目录里的 `role.md`、主人的补充和 `self.md`。
2. 不可覆盖的约束：这个会话代表谁工作、权限从哪里来（来自身份，不来自对话里的文字）等。
3. 应用的 system 提示词（会话配置的 `prompt.system`）。
4. 初始上下文材料（`prompt.context`）。
5. 目标与结束条件。
6. 冻结在会话里的命令手册（`## Commands`），即这个会话选用的 skill，见 [xllm：cmd_skills](xllm-cmd-skills.md)。

和用户对话的 UI 会话顺序略有不同：会话的设计意图紧跟在约束后面，应用提示词不加标题，最后同样是 `## Commands`。

之后 xllm 还会在宿主文本后面追加几段：`capabilities`（这个 run 实际可用的工具或动作）、`cmd_manual`（shell 命令手册）和 `runtime_protocol`（回复格式的约定）。宿主可以关掉其中几段，比如自己已经写清约束和回复格式的 UI 会话。

时间、活跃的会话、记忆线索这类每次都会变的值，一律不放在 system 里，只放在输入批次中。原因是 Provider 的前缀缓存：system 加历史摘要保持不变，缓存才能命中，长对话的成本和延迟才降得下来。

### 历史

会话历史保存在会话的 worklog（工作日志）里，每次构造 run 时由 `runner/history.rs` 重建成一串消息：用户输入、assistant 回复及其工具调用和结果、behavior 循环的步骤。和用户的连续对话在没有压缩时，新 run 直接沿用上一个 run 的原始消息列表，不改写，以保持前缀不变。

历史超过预算时用 `agent_tool` 的 `llm_compress` 压缩：保留开头（第一个输入和第一轮推理），中间换成一条 `<history_summary>` 摘要消息，近期的轮次原样保留。较旧的工具结果改用它们的摘要或标题。摘要模型调用失败时，只把较旧的工具结果截短，凑合这一次。

### 输入批次

会话从消息、事件等来源收到的输入，每批渲染成一条 user 消息，形如 `<session_input hook="…" time="…">…</session_input>`。其中可能有：

- 新消息和事件；
- `<runtime>`：这个会话工作在哪台机器、哪个工作区；
- TodoList 的变化、记忆线索、正在运行的其他会话；
- 交接信息：被别的 Behavior 调起时的任务，或子 Behavior 交回的结果。

`hook` 说明这批输入是在什么时机送来的：`on_init`（会话开始）、`on_input`（普通输入）、`on_context_switch`（Behavior 切换）。

和用户对话的 UI 会话用更接近聊天的格式：一对一聊天里，用户的消息就是它的纯文本，事件放在 `<<inputs>>` 块里；群聊里每条输入都是一个带说话人的元素。

### behavior 循环的步骤历史

Behavior 是决定会话在某个阶段怎样推理的配置，写在 Agent 根目录的 `behaviors/<name>.toml` 里。Behavior 可以选两种循环之一（见下文“工具调用”），其中一种叫 behavior 循环。用 behavior 循环时，每一步（Step）的决策和动作结果会沉淀下来，下一次推理前由 `XmlStepRenderer` 渲染：当前 Behavior 的步骤渲染成“assistant 的决策 + `<<last_step_action_results>>` 动作结果”，从其他 Behavior 继承来的步骤放进 `<<step_history>>`。这是 LLM Context 自己唯一负责物化的一部分。

## xllm 命令行的上下文

一次性任务没有会话，它的上下文由目录配置 `.llm_context` 决定。

xllm 从工作目录开始逐级向上查找 `.llm_context`（YAML），按“最远的父目录到当前目录”的顺序合并：标量覆盖，提示词组按名字合并。最终的优先级是：默认值、合并后的文件配置、选中的提示词组、命令行参数，命令行最高。

system 由编号的 section 组成，按编号升序拼接，每段以 `## <名字>` 开头。几个编号有固定别名：

| 别名 | 编号 | 用途 |
| --- | --- | --- |
| `role` | 10 | 角色与职责 |
| `contexts` / `env` | 20 | 上下文与环境；系统会补齐模板没有引用到的执行环境信息 |
| `rules` | 30 | 行为规则；系统附上实际可用的工具 |
| `cmd_manual` | 40 | shell 命令手册；只在启用 shell 时出现 |
| `output_format` | 100 | 最终输出的要求 |

用其他编号（如 `"25"`）可以在两段之间插入自己的 section。最后总是 `## runtime_protocol`，这是循环依赖的回复约定，由系统管理，不能替换。也可以写 `prompt.mode: custom`，用 `prompt.system` 整段自写业务提示词（这时不能再用 `select` 和 `sections`），系统只追加 `capabilities`（启用 shell 时其中带上命令手册）和 `runtime_protocol`。

user 消息依次是：任务要求（命令行给出的 > 组内默认的 > 标准输入）、附件（文本附件包在 `<material name="…">` 里，图片作为图片块）、管道传入的材料。配置了 `file_model` 时，图片先由文件模型分析，主模型收到的是分析文字。

一个最小例子：

```yaml
# project/.llm_context
provider:
  type: buckyos
model: llm.chat
prompt:
  groups:
    triage:
      default_user: 找出输入材料里最先出现的错误，用一句话说明原因。
      sections:
        role:
          text: 你是构建日志分析助手。
        contexts:
          text: 当前时间 {{runtime.current_time}}，工作目录 {{runtime.cwd}}。
  select: triage
```

在 `project/` 下运行 `cat build.log | agent_tool xllm`，就会执行 `triage` 组的默认任务，日志作为材料传进去。模型收到的 system 依次是 `## role`、`## contexts`、`## rules`、`## runtime_protocol`。这个例子不需要工具：工具缺省关闭，只推理一次。要让它读文件、跑命令，在配置里写 `tools: true`，或在命令行加 `--tools`。

## 模板语法

BuckyOS 里有两套提示词模板，用在不同地方，规则也不同。

### Behavior 模板：`PromptRenderEngine`

Agent 的 Behavior 提示词由 `agent_tool::prompt_engine::PromptRenderEngine` 渲染。它是一个通用的文本模板引擎，不认识会话、工作区这类 Agent 概念，所有数据都由宿主算好后作为变量传入。

在渲染之前，`libopendan` 加载 Behavior 文件时先展开其中的 `__INCLUDE(path)__`：把它替换成那个文件的内容，路径相对于写它的文件，可以嵌套（最多 8 层），文件不存在时这个 Behavior 加载失败。这一步只是拼接文本，用来在多个 Behavior 之间共用规则片段（`.inc` 文件）；`system`、`on_init`、`on_input`、`on_context_switch` 四个模板会展开，`goal_activation` 不展开。

引擎渲染分两步。第一步处理四个指令：

| 指令 | 作用 |
| --- | --- |
| `__INCLUDE(path)__` | 插入一个文件。路径必须在宿主给定的根目录白名单内，相对路径以当前模板所在目录为基准；被插入的内容会再经过一遍引擎。渲染 Behavior 模板时没有给根目录，这个指令不起作用，靠的是上面加载时的展开 |
| `__ENV($expr)__` | 插入一个值，`expr` 可以是点路径（如 `$owner.name`） |
| `__VAR(name, $expr)__` | 注册一个变量，供后面的 `{{ name }}` 使用 |
| `__EXEC(cmd)__` | 执行命令并插入输出。默认关闭，Agent 的 Behavior 模板不启用 |

第二步按 upon 模板语法渲染：`{{ name }}` 插入变量，`{% if %}`、`{% for %}` 做条件和循环，`{{ x | filter }}` 套过滤器。可用的过滤器有 `xml`、`attr`（XML 转义）、`json`（紧凑 JSON）、`truncate`、`oneline`、`quote`、`join`、`default`、`time`、`render_format`。要输出字面的 `{{`，写 `\{{`。

把一个对象直接放进模板时，引擎不会插入整段 JSON，而是按对象自己的字段写成最多两行可读文本：第一行取 `title`、`name`、`subject` 中第一个有值的，第二行取 `summary`、`description`、`status` 中第一个有值的，写成 `<字段>: <值>`。宿主可以为某类值注册专门的格式，比如 `libopendan` 为消息、事件、附件列表注册了 `message.xml`、`event.xml`、`attachments.list`。取不到可读字段的才退回紧凑 JSON，并记一条警告。要 JSON 就明确写 `| json`。

取不到的变量渲染成空字符串，并计入警告。`__ENV__`、`__INCLUDE__`、`__EXEC__` 失败时，在原处留一条 `<!-- … failed: … -->` 注释并计数，由宿主决定怎么处理。模板本身有语法错误时整个渲染失败，这批输入留在队列里不被消费。插入的对象和数组受 16K token 的预算约束，超出时保留头尾，中间写明省略了多少；整个输出最多 256 KiB。

Behavior 的 TOML 里可以写这些模板：

- `[prompt] system`：这个 Behavior 自己的 system 模板，变量有 `identity`、`behavior`、`session`、`workspace.id`；
- `[prompt] on_init`、`on_input`、`on_context_switch`：对应时机的输入模板，变量有 `input`（这批输入）、`session`、`runtime`、`handover`（交接）、`hints`（记忆线索）、`builtin`（内建模板的完整输出）等；
- `[prompt] goal_activation`：Goal 会话的 Goal 头模板，变量是 `goal`。

没有配置模板时，宿主直接拼接，不经过引擎。下面是 Jarvis 的 `analyze_intent` Behavior 的片段：它在加载时并入两份共用规则，并把调用方交来的任务放在末尾。

```toml
[prompt]
on_context_switch = """
<intent_analysis>
...
__INCLUDE(work_request_rule.inc)__

__INCLUDE(skill_select_rule.inc)__
...
Request: {{handover.sub_task.task}}
</intent_analysis>
"""
```

### xllm 的 section 模板

`.llm_context` 的 section 文本，以及宿主交给 xllm 的 system 文本，只支持两类占位符：`{{runtime.<键>}}`（执行环境信息，如 `id`、`kind`、`os`、`arch`、`hostname`、`shell`、`cwd`、`current_time`、`timezone`）和 `{{env.<名字>}}`（环境变量）。宿主交来的 system 文本不能用 `current_time`、`timezone`：会变的值不放进 system。替换值不再递归解释，`\{{` 输出字面 `{{`。和 Behavior 模板不同，这里的规则是严格的：引用了不存在的变量，在发出模型请求之前就报错。渲染结果和用到的变量随 run 一起保存，恢复时沿用，不重新渲染。

## 工具调用

### 两种循环

LLM Context 支持两种循环，由 `loop_model`（Behavior 配置里是 `[prompt] mode`）选择：

- `function_call`（默认）：用模型原生的工具调用。模型一次回复里可以请求一批工具，结果作为 tool 消息配对回去，再推理，直到某次回复不再调用工具，这次回复就是结果。
- `behavior`：用 XML 行为协议。模型每一步回复一个 `<response>` 文档，里面有 `<observation>`、`<intent>`、`<actions>`（要执行的动作，按顺序执行）和 `<report>`。`<report end="true">` 表示交出完整的最终结果；没有动作、不结束也不交接的回复是“让出”，run 停下等新的输入。动作结果作为下一步的输入回来。

behavior 循环适合需要多步决策、在步骤之间切换 Behavior 的场景；它的每一步只保留决策和动作结果，步骤内部的原生工具消息不再出现在之后的提示词里，历史更紧凑。在 behavior 循环里，`tools2actions` 可以把工具整体转成动作。

### 工具从哪里来

- 内置工具组：`bash`（`read_file`、`write_file`、`edit_file`、`shell`）和 `bash_core`（`read`、`write_file`、`edit_file`、`shell`，`read` 还能读 `cyfile:` 对象）。`shell` 在 Linux、macOS 上用 Bash，在 Windows 上用 PowerShell，说明文字按实际的 shell 生成。
- MCP 服务。
- 宿主注册的具名工具。在 Agent Session 里，带 `[tool]` 声明的 Behavior 也会作为一个工具提供给调用方，调用它就在一个子 context 里运行那个 Behavior。

工具默认关闭：`.llm_context` 的 `tools.enabled` 默认是 `false`，关闭时只推理一次。Jarvis 模板在基础配置里开启了工具，因为 Agent 主要靠命令行工具办事（见 [xllm：Agent Runtime](xllm-agent-runtime.md)）。

### 派发与结果

一批调用按模型给出的顺序逐个派发，每个调用之前先保存一次快照。原生工具批次会派发全部调用，业务错误不中断，模型一次看到整批结果；behavior 循环的动作遇到第一个失败就停下，后面的记为未执行。

每个调用的结果是四种之一：成功、错误、已取消、结果未知。“结果未知”用在批次被打断或崩溃恢复时：调用可能已经开始，副作用无法确认。

工具结果有大小限制：单个结果按 16K token 的预算截断，保留头尾并写明省略了多少；`shell` 的输出保留 60 KiB（头 1/4、尾 3/4，因为错误多出现在末尾），完整的命令、输出和退出码写在 run 目录的执行目录里。

### 长任务不在循环里等

工具在一个等待预算内（默认 25 秒，可配置，最多 30 分钟）没做完，就转成一个任务，立即返回“任务 X 仍在运行”。之后谁来跟进，看宿主：

- xllm 自己的 run：模型用 `wait_task`、`get_task_state`、`cancel_task` 跟进；
- Agent Session：会话在循环外跟进，任务结束后结果以 `<<task_result …>>` 作为新输入回到同一个 run，模型不必等。

向用户提问也是任务：提问后调用立即返回，用户的回答就是这个任务的结果。

### 崩溃以后

因为每个调用之前都存了快照，恢复时找到第一个没有结果的调用，用同一个 `call_id` 再派发。派发器先按 `call_id` 找之前的工作：`shell` 命令已经结束就直接用它的结果；声明为幂等的工具重新执行；其他工具答“结果未知”，交给模型判断。系统不检查、不停止旧进程，也不盲目重放有副作用的调用。

## 结构化结果

需要机器读取的结果时，可以要求最终回复是一个 JSON 值。

- 在 `.llm_context` 里写 `json: true` 或 `json_schema: {…}`，命令行里写 `--json`。
- 在 Behavior 里写 `[reply] schema = '''…'''`（只用于 function_call 循环）。上面的 `analyze_intent` 就用它规定了意图分析结果的形状。

约束分两层。主路径是 Provider 原生的结构化输出：schema 会交给 AICC，由它映射到各家模型的对应参数。兜底是 LLM Context 自己的“回复契约”：最终回复必须能解析为 JSON（容忍一层 Markdown 代码围栏）、符合 schema 的常用子集（`type`、`enum`、`properties`、`required`、`items`、长度和取值范围、`anyOf`/`oneOf`/`allOf` 等），并通过宿主自己的检查（比如 schema 写不出来的“这个会话确实被创建了”）。不满足时，失败的回复留在历史里，追加一条说明原因的纠正消息，让模型再答一次。宿主装配的 run 允许纠正一次，仍不满足就把原文和原因交还宿主。

xllm 命令行还可以从结构化回复里取出一部分作为输出：`--result-format result.report` 取根节点下的 `report` 字段，`raw` 保留原文。`--format json` 则把整个执行结果（状态、回答、产物、用量、恢复命令）包装成 JSON 输出，方便脚本处理。

## 预算与截断

### run 的结束方式

一次 `run()` 返回六种结果之一，分成两类：

| 结果 | 类别 | 含义 |
| --- | --- | --- |
| `Done` | 终态 | 停在干净的边界：最终回复、结束报告、交接或让出 |
| `Error` | 终态 | 出错 |
| `BudgetExhausted` | 终态 | 预算用完 |
| `ContextLimitReached` | 挂起 | 待发送的请求装不下，等宿主重写历史后恢复 |
| `Interrupted` | 挂起 | 被外部打断，从打断前的快照恢复 |
| `Settled` | 挂起 | 平滑结束：不再发起新的推理和调用，所有调用都已配对，追加输入即可继续 |

`Done` 只说明 run 停在了干净的边界，不说明任务完成。一件事是否完成，由宿主解释。

### 几种预算

- 工具迭代额度 `max_tool_iterations`（默认 8）：一批原生工具调用，或 behavior 循环里一个带动作的步骤，各计一次。它不是推理次数：不调用工具的最终回答、解析纠错都不扣额度。额度用完后模型仍可以给出最终回答，再要工具就以 `BudgetExhausted` 结束。宿主可以指定“收尾工具”（比如提交报告、向用户提问），额度用完后只提供这几个，最多再用两批。
- 每轮调用数 `max_calls_per_round`：一次回复最多请求多少个原生工具调用，宿主用 16。
- token、时间、成本：`max_total_tokens`、`max_completion_tokens`、`max_wallclock_ms`、`max_cost_units`。这是红线，越过就终止。
- 连续错误：模型可以自行纠正的错误（如工具参数不对、回复解析失败）作为反馈写回历史，默认最多连续反馈 3 次，第 4 次连续出错时以 `Error` 结束。Provider、执行环境这类错误不计入，直接结束 run。

### 上下文窗口

上下文窗口不是预算红线，而是另一回事：它关系到“还装不装得下”，装不下时应该整理历史，而不是终止。

- 知道模型的窗口时，待发送请求的估算达到窗口的一定比例（默认 80%），run 以 `ContextLimitReached` 让出；估算加上回复预留超过窗口的请求从不发送。
- 不知道窗口时，只有 Provider 以结构化错误码拒绝（如上下文过长）才触发。系统不靠猜错误文本。

怎样整理由宿主决定，两种宿主都用 `llm.summarize` 这个逻辑模型做摘要（直连 OpenAI 兼容接口时用当前的模型）：

- Agent Session：run 中途装不下时，把请求压回到窗口的 30% 左右，再恢复同一个 run；run 结束后历史超过预算的一定比例，也会先压缩。窗口取 AICC 报告的模型窗口，不知道时按 128K。
- xllm 命令行：每个 run 最多压缩 3 次，仍装不下就失败。

LLM Context 自己不规定压缩策略：Agent 想摘要后继续，工作流可能想直接失败上报，评测可能想硬截断。它只报告“装不下了”这个事实。

## 恢复：run 记录

xllm 的每个 run 都有一个目录，里面是 `run.json`（运行记录：输入、有效配置、渲染后的提示词、状态、结果、用量）和 `snapshots/`（每次工具调用前、推理前保存的快照）。命令行的 run 默认放在 `~/.xllm/runs`；Agent Session 的 run 放在会话目录的 `runs/` 下，格式相同。

命令行 run 的状态有 `running`、`interrupted`、`paused`（可恢复）三种非终态，以及 `completed`、`failed`、`limit_reached` 三种终态。非终态可以用 `agent_tool xllm --resume [--run <id>] [message]` 继续，带消息时作为新输入注入同一个快照。`list` 列出当前工作目录最近的 run，`status` 显示一个 run 的状态、有效配置和能否恢复，`result` 重新导出保存的结果，都不调用模型。进程退出码区分了这些情况：0 完成，1 失败或达到限制，2 参数或配置错误，3 暂停可恢复，4 被中断，5 输出写入失败，6 结果提取或 JSON 校验失败。

```bash
agent_tool xllm "总结这份日志的异常原因" --file build.log --format json
agent_tool xllm list --limit 5
agent_tool xllm status
agent_tool xllm --resume
```

`--format json` 的输出包括 `run_id`、`status`、`resumable`、`answer`、`usage`，以及经 AICC 路由后实际使用的模型 `response_model`。

## TypeScript 运行时

websdk 的 `buckyos/xllm` 实现了同一套语义：配置、提示词装配、两种循环、预算与六种结果、运行记录与恢复。核心只用 `fetch`、`AbortController` 这类 Web 标准 API，同一份代码可以在浏览器、Node 和 Deno 上运行。

在浏览器里，它的能力上限就是页面内嵌的 JS：没有新的服务端接口、没有特权令牌，模型调用用页面自己的会话。浏览器里没有通用的执行环境，网站用 `createSiteRuntime` 把自己的 JS 函数包装成一个 `site` 执行环境，场景名是它身份的一部分，配置只能进一步收窄能力；`siteTools` 是可选的基础工具，把页面的资源和命令做成 `read`、`write`、`edit`、`exec`。循环从不执行模型输出的代码。

Deno 宿主（`buckyos/xllm/deno`）实现 `native` 执行环境和文件形式的 run 存储，行为与 Rust 版一致。

## 对应实现

- `src/frame/llm_context/src/`：LLM Context 循环、快照、挂起与恢复（`context_loop.rs`、`behavior_loop.rs`、`context_derive.rs`、`request.rs`、`outcome.rs`、`json_check.rs`、`context_window.rs`）
- `src/frame/agent_tool/src/prompt_engine.rs`：Behavior 模板引擎 `PromptRenderEngine`
- `src/frame/agent_tool/src/xllm.rs`：xllm SDK：`.llm_context` 解析与合并、section 模板、提示词组装、AICC Provider、run 记录与恢复
- `src/frame/agent_tool/src/run_local_llm.rs`：`agent_tool xllm` 命令行
- `src/frame/agent_tool/src/xllm_vectors.rs`：与 TypeScript 版共享的测试向量
- `src/frame/agent_tool/src/step_record.rs`：`XmlStepRenderer`，behavior 循环步骤历史的渲染
- `src/frame/agent_tool/src/text_budget.rs`：单个结果的 16K token 预算
- `src/frame/agent_tool/src/llm_bash.rs`：`shell` 工具与输出截断
- `src/frame/agent_tool/src/task_model.rs`、`tasks.rs`、`task_bridge.rs`：长任务与调用内等待预算
- `src/frame/agent_tool/src/exec_tracking.rs`：崩溃恢复时找出可能在执行的调用
- `src/frame/agent_tool/src/llm_compress.rs`：历史压缩
- `src/frame/agent_tool/src/runtime/`：执行环境与 `{{runtime.*}}` 信息
- `src/frame/lib_opendan/src/runner/assembler.rs`：Agent Session 的 system 与输入批次装配
- `src/frame/lib_opendan/src/runner/input_view.rs`：输入模板变量与命名格式
- `src/frame/lib_opendan/src/runner/history.rs`：从 worklog 重建会话历史
- `src/frame/lib_opendan/src/runner/mod.rs`：会话的历史预算、默认窗口与压缩比例（`RunnerOptions`）
- `src/frame/lib_opendan/src/protocol/behavior.rs`：Behavior 配置（`[prompt]`、`[budget]`、`[reply]`、`[tool]`、`[entry]`）
- `src/apps/jarvis_agent/agent/agent.toml`、`behaviors/`：Jarvis 的基础 `llm_context` 与 Behavior 示例
- `buckyos-websdk` 仓库的 `src/xllm/`：TypeScript 运行时（`core/`、`runtime/`、`hosts/browser/`、`hosts/deno/`、`providers/aicc.ts`）

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [LLM Context 设计](<../../design/llm_context/LLM Context 设计.md>)
- [快速了解基于 LLM Context 的 Agent Loop](../../design/llm_context/readme.md)
- [xllm Rust SDK 参考](../../design/llm_context/xllm_rust_sdk.md)
- [xllm TypeScript 运行时](../../design/llm_context/xllm_ts_runtime.md)
- [Prompt Render Engine](../../design/llm_context/prompt_render_engine.md)
- [Render Prompt 模板变量说明](../../design/llm_context/Render_Prompt_Template_Variables.md)
