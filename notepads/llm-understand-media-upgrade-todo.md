# llm_understand_media 升级 TODO：能直接给模型就直接给，不能的进工作流

日期：2026-12-05（第三稿，按 owner 当天画的流程图重写）
来源：
- MessageHub 语音条向 Agent 提问（2026-12-04 实施，未提交）。宿主先转写，转写对不上时提示词让 Agent 对录音跑 `llm_understand_media`。这条退路现在听不到新东西（§1.1）。
- [jarvis-prompt-review-followup-todo.md](jarvis-prompt-review-followup-todo.md) §5 M4、Q13。owner 的答复：“另起一单，这个是要专门做的。现在的多模态模型肯定都能支持视觉视频，但对pdf,音频等的支持各自不同”。本文就是这一单。
- [LLM Understand Media](../design/llm_context/LLM%20Understand%20Media.md) §4.4、§4.6、§4.7、§6.3、§9。

状态：立项，未实施。待定问题已全部答复：第一稿的 Q1、Q3、Q7、Q9，整体流程图（§0），图的三处细节（§0.1 末，含 P1），§5 的 P2–P6（§0.3）。答复都已并入正文，可以按 §4 的顺序实施。

## 0. 结论

owner 的流程图（2026-12-05）：

```text
输入文件
   │
是否可以直接给模型？ ──不能──▶ 进工作流处理
   │能                              │
   ▼                                ▼
LLM 推理                 得到可缓存的文件 / 文件夹（企业流程进永久知识库）
   │                         │文件              │文件夹
   │                         ▼                  ▼
   │                      LLM 推理           AgentLoop
   │                         │                  │（里面可能多次调 llm_understand_media）
   ▼                         ▼                  ▼
  结果 ◀─────────────────────┴──────────────────┘
```

“是否可以直接给模型”和当前能用的模型有关，是机械判断。

落到实现上是四件事：

1. **AICC 说清楚模型会什么、能收多大。** 每个模型在元数据里写明能不能听音频、看视频、读文档，以及每类输入的上限。`route_resolve` 把这些带出来。这是那个机械判断的全部依据。
2. **内核只做判断和推理。** 能直接给：一次推理。不能：进工作流，拿回一个文件或一个文件夹。文件：一次推理。文件夹：整包放得下就一次推理，放不下进 AgentLoop。
3. **转换全在工作流里。** 按类型分流、缩图、转写、PDF 分页、视频分段抽帧都是工作流的步骤，产物默认进缓存。企业可以换成自己的工作流，把产物放进永久知识库保存。
4. **文件夹由 AgentLoop 读。** 它用读文件、搜索这些工具翻文件夹，需要看某一页、某一帧时再调 `llm_understand_media`。工具里现在那套自己选页的逻辑退役。

用途只有两个：图片用 `llm.vision`，其余用 `llm.media`。

内核的全部流程：

```text
understand(输入, goal):
    模型 = 路由(输入是图片 ? llm.vision : llm.media)
    if 能直接给(输入, 模型) and not 一律进工作流:    # 机械判断；开关是企业的设置，默认关
        return 推理(模型, 输入, goal)
    产物 = 工作流(输入, 模型的能力和上限)             # 可缓存
    if 产物是文件:
        return 推理(模型, 产物, goal)
    if 产物是文件夹:
        if 整包放得下(产物, 模型):                    # 同一个机械判断
            return 推理(模型, 产物里的全部内容, goal)
        return AgentLoop(模型, 产物, goal)            # 里面可以对文件夹里的文件再调 understand
```

### 0.1 流程图定下来的事

| 问题 | 图给的答案 | 相对第二稿 |
| --- | --- | --- |
| 直传与否由谁判断 | 内核，机械判断，依据是当前能用的模型 | 第二稿放进了工作流，改回内核 |
| 工作流管什么 | 只管“不能直接给”的输入 | 第二稿让所有输入都过工作流 |
| 工作流产出什么 | 可缓存的文件或文件夹 | 第二稿的 `direct` / `catalog` / `rejected` 三选一作废 |
| 一条入口还是每类一条（N2） | 图上只有一个“进工作流处理”，我按一条入口、里面分流来做 | 同第二稿的建议 |
| 文件夹怎么读 | AgentLoop，里面可以多次调 `llm_understand_media` | 第二稿留着工具自己的选页逻辑，现在删掉 |
| 检索词翻译用哪个模型（N1 第三条） | 选页逻辑没有了，这个问题不存在了 | — |
| 模型不会听音频时怎么办（Q5） | 不能直接给，进工作流转写成文本文件，再推理 | 同第二稿的建议 |
| 企业怎么用 | 换工作流，产物进永久知识库 | 第二稿只写了审计 |

owner 随后确认的三点（同日）：

| 确认 | 落点 |
| --- | --- |
| 太大的图片 `llm.vision` 也不能直接处理 | §3.1：图片同样先过机械判断，超限的进工作流缩小 |
| 有的 `llm.media` 模型明确说明能处理多大以内的 PDF，就直接给它处理 | §3.1、U2：PDF 能不能直接给，只看模型写明的上限 |
| 文件夹就是让 `llm_understand_media` 的这个循环继续处理。它是一个命令行工具，所以能这么用 | P1 定了：循环在工具内部，不交回调用方 Agent。§3.4、U10 |

### 0.2 owner 之前的裁决（2026-12-05）

| # | 裁决 | 落点 |
| --- | --- | --- |
| Q1 | `llm_understand_media` 原理上就用 `llm.vision` 和 `llm.media` | U8。设计 §4.4 的路由表删掉 |
| Q3 | 音视频输入沿用 `Document`。用工作流做机械分流，目的是企业环境下可以配置专门的工作流（输入有审计需要） | U3、U5、U7 |
| Q7 | 上限是模型的，不是 AICC 的，要改。大的单个文件转成可以长期使用的目录；长视频照这个路子转成文件夹（所有语音的文本、分段的抽帧图片等）。由工作流控制。内核更简单 | U2、U4、U6、U9 |
| Q9 | `llm_explore` 默认用途改成 `llm.find` | U14 |

没答的几条我按当时的建议做：能力项叫 `audio_understand`（Q4）；存疑的转写写进 `--goal`，不加参数（Q6）；转写置信度先不带给 Agent（Q10）；第一轮核对 `llm.media`、`llm.vision` 默认树里排前的云端模型和本机默认的 `qwen3.5-4b`（Q11）。不同意请直接改。

### 0.3 owner 对 P2–P6 的答复（2026-12-05）

| # | 答复 | 落点 |
| --- | --- | --- |
| P2 | 按建议：对文件夹再做一次同样的机械判断，整包放得下就一次推理，放不下才进 AgentLoop | §3.2、§3.4、U10 |
| P3 | 好：给企业留一个“一律进工作流”的开关，默认关 | §3.1、U7 |
| P4 | 按建议：先只做环境变量 `LLM_UNDERSTAND_MEDIA_WORKFLOW`，由 runtime 注入，来源是 OpenDAN 的设置项 | U7 |
| P5 | 按建议：AICC 只留一个保护自身的总量上限，做成设置项。这个值应该足够大，比已知的最大的模型处理能力大 10 倍 | U4 |
| P6 | 按建议：宿主的预转写本单不改，先看 V8 的账 | §7 |

## 1. 起因

### 1.1 语音条

现在的流程（[Session Input Protocol](../design/opendan/protocol/Session%20Input%20Protocol.md) §8）：

1. 用户在 MessageHub 发语音条。opendan 在投递前调一次 AICC `audio.asr`，文字随投递进会话，原始录音仍是附件。Agent 看到的是“转写文字 + `[voice message 0:04, transcribed -> <位置>]`”。
2. 转写文字对不上对话（乱码、别的语言、半截话）时，提示词让 Agent 跑 `llm_understand_media <位置> --goal "…"`。这是 owner 12-04 的裁决：平时用转写省 token，转写不好再让模型听原始录音。

第 2 步现在不成立。`llm_understand_media` 对音频做的事，是再调一次同一个 `audio.asr`，然后把文字交给 `llm.chat`（[llm_understand_media.rs:1998](../src/frame/agent_tool/src/llm_understand_media.rs#L1998)、[:2801](../src/frame/agent_tool/src/llm_understand_media.rs#L2801)）。模型拿到的还是那段对不上的文字，结论不会变。

按新流程：`llm.media` 的模型会听音频时，录音能直接给，模型听到的是录音本身。不会听时进工作流转写，结果里写明这只是语音识别的文字，Agent 不再试，请用户重说或打字。

### 1.2 M4 / Q13

- `llm_understand_media` 的默认模型是 `llm.vision`，音频分析和检索词翻译用 `llm.chat`。媒体文件按目的应是 `llm.media`。
- `llm_explore` 默认用 `llm.summarize`。和媒体无关，Q13 把它和上一条放在一起，本文作为 U14 带上。
- owner 指出的重点：各模型对 PDF、音频的支持不同。所以要按当前模型的能力来判断。

## 2. 现状

| # | 事实 | 位置 |
| --- | --- | --- |
| 1 | 默认模型：图片、PDF、视频帧用 `llm.vision`；音频转写后的分析用 `llm.chat`；检索词翻译用 `llm.chat` | [llm_understand_media.rs:48-49](../src/frame/agent_tool/src/llm_understand_media.rs#L48-L49)、[terms.rs:19](../src/frame/agent_tool/src/llm_understand_media/terms.rs#L19) |
| 2 | `llm.media` 在默认逻辑树里：门槛是 32k 上下文和视觉，默认排前的是 gemini-flash:low、gemini-pro、gpt-mini、claude-sonnet、grok-standard、qwen-omni-flash。没有调用方 | [default.logical-tree.json:19](../src/frame/aicc/driver_metadata/logical-tree/default.logical-tree.json#L19) |
| 3 | 判断和分流都写在工具里：`prepare_media_content` 按类型、大小、页数决定直传、缩小还是转换，再去调对应的工作流定义。阈值是工具里的常量和环境变量（文档直传 20 MiB、20 页算长等） | [:1984](../src/frame/agent_tool/src/llm_understand_media.rs#L1984)、设计 §4.6.1 |
| 4 | 转写在工具里：音频和视频音轨都由工具直接调 `audio.asr`，要求同步返回 | [:2801](../src/frame/agent_tool/src/llm_understand_media.rs#L2801)、[:2764](../src/frame/agent_tool/src/llm_understand_media.rs#L2764) |
| 5 | 读文件夹（目录）靠工具自己的选页逻辑：词法打分、检索词翻译、均匀取页、分配文本和图片额度，然后一次推理。旁路模型不开工具，嵌套深度上限是 1 | [pipeline.rs:1533](../src/frame/agent_tool/src/llm_understand_media/pipeline.rs#L1533) `plan_pages`（这个文件 2035 行）、`terms.rs`（333 行）、[:665](../src/frame/agent_tool/src/llm_understand_media.rs#L665)、设计 §4.7、§6.3 |
| 6 | 长文档分窗口（200 页一个 Run）和合并也在工具里 | [:2339](../src/frame/agent_tool/src/llm_understand_media.rs#L2339) |
| 7 | 已有一个带工具的旁路循环可以照着做：`llm_explore` 在一个本地目录上起 xllm Run，带只读的 `exec` 和 `read_file`，最多 16 轮工具调用 | [llm_explore.rs](../src/frame/agent_tool/src/llm_explore.rs) |
| 8 | 工作流只做转换：四条系统定义 `media.image`、`media.pdf`、`media.video`、`media.document`，由工具按类型挑一条来调 | `src/kernel/workflow/defs/media.*.json` |
| 9 | 工作流的 DSL 有分支节点；能直接调 AICC 的方法，包括 `audio.asr`，AICC 返回异步任务时会等它结束（最长 30 分钟）。不能在一条定义里调另一条定义 | `defs/media.page.json` 的 `branch`、[adapters/aicc.rs](../src/kernel/workflow/src/adapters/aicc.rs) |
| 10 | 视频只均匀抽帧，一次最多 64 帧，默认 16 帧；没有按时间分段，没有带时间戳的全文转写。长 PDF 有完整目录和本地展开，视频没有 | [media.video.json](../src/kernel/workflow/defs/media.video.json) |
| 11 | AICC 的资源上限是代码里的固定值：单个 32 MiB、一次请求合计 64 MiB，每个调用点都用这组默认值，和选中的模型无关 | [resource/mod.rs:179](../src/frame/aicc/src/resource/mod.rs#L179) |
| 12 | 模型元数据里和输入有关的只有 `vision`、`document` 两个开关。`video_understand` 只有常量，没有模型声明。没有“能听音频”这一项。全模态的 `qwen3.8-omni-flash` 只标了 `vision` | [aicc_client.rs:1533](../src/kernel/buckyos-api/src/aicc_client.rs#L1533)、`frame/aicc/driver_metadata/models/*.json` |
| 13 | 按模型写上限已有先例：Gemini 的转写模型写了 `audio.max_input_duration_seconds: 3600` | [gemini.model.json:584](../src/frame/aicc/driver_metadata/models/gemini.model.json#L584) |
| 14 | `route_resolve` 返回选中的模型和 `enabled_capabilities`，不带上限 | [aicc_client.rs:3171](../src/kernel/buckyos-api/src/aicc_client.rs#L3171) |
| 15 | `AiContent` 没有音视频变体。但 Gemini 的两个协议客户端、Qwen Responses（只有视频）已经会把 MIME 是音视频的 `Document` 编成音视频输入。Claude Messages 把任何 Document 都编成 `document` 块发出去；Chat Completions 的 LLM 绑定不接 Document | [gemini.rs:1556](../src/frame/aicc/src/protocol/gemini.rs#L1556)、[gemini_generate_content.rs:333](../src/frame/aicc/src/protocol/gemini_generate_content.rs#L333)、[derived_responses.rs:258](../src/frame/aicc/src/protocol/derived_responses.rs#L258)、[claude_messages.rs:719](../src/frame/aicc/src/protocol/claude_messages.rs#L719)、[openai_chat_completions.rs:549](../src/frame/aicc/src/protocol/openai_chat_completions.rs#L549) |
| 16 | AICC 把对象读进内存后内联给 Provider，没有接任何 Provider 的文件上传接口 | [resource/mod.rs](../src/frame/aicc/src/resource/mod.rs) |
| 17 | `llm_understand_media` 是命令行工具：Session 的 bin 目录里有一个同名 helper，指向 `agent_tool llm_understand_media`，Agent 从 shell 调。它做推理用的是一个 xllm Run，现在关着工具、只推理一次 | [baseline.rs:91](../src/frame/lib_opendan/src/baseline.rs#L91)、[bin_overlay.rs:268](../src/frame/lib_opendan/src/runtime/bin_overlay.rs#L268)、[:661](../src/frame/agent_tool/src/llm_understand_media.rs#L661) `media_overrides` |

## 3. 目标形态

### 3.1 机械判断：能不能直接给

输入：文件的类型、字节数，以及便宜就能读到的页数、时长、尺寸；`route_resolve` 给出的当前模型的能力和上限。不调模型。

| 输入 | 能直接给的条件 |
| --- | --- |
| 图片 | 格式模型接受，尺寸和字节在上限内 |
| 音频 | 模型有 `audio_understand`，字节和时长在上限内 |
| 视频 | 模型有 `video_understand`，字节和时长在上限内 |
| PDF | 模型有 `document`，字节和页数在上限内 |
| 纯文本、JSON | 放得进模型的窗口 |
| 其余（Office、归档等） | 不能 |

没写上限的那一类按“不能直接给”处理。路由查不到时按“都不能”处理。

企业可以打开“一律进工作流”的开关（P3，默认关）。打开后这个判断恒为“不能”，由企业的工作流自己决定原样放行还是转换。

两点和现在不同：
- “多少页算长”不再是工具里的 20 页。边界就是模型的上限，一份 60 页的 PDF 只要模型收得下就直接给。好处是不用等转换，代价是这一次调用的 token 多。V7 会量这个差别。
- AICC 不替调用方换模型。当前模型不会的，进工作流转成它会的形态；想让它会，就把 `llm.media` 配成会的模型。

### 3.2 工作流：产出文件或文件夹

输入是文件和当前模型的能力、上限（原样来自 `route_resolve`）。输出二选一：

| 产出 | 含义 | 内核接下来 |
| --- | --- | --- |
| 文件 | 一个能直接给当前模型的文件 | 一次推理 |
| 文件夹 | 一组文件加一份清单，整体能长期使用 | 整包放得下当前模型就一次推理，放不下进 AgentLoop（P2） |

工作流失败（格式不支持、工具缺失、企业的流程拒绝这份输入）按现有的结构化错误返回，内核把原因告诉 Agent，不调模型。

系统自带的工作流这样分流：

| 输入 | 产出 |
| --- | --- |
| 超限的图片 | 文件：缩小后的图 |
| 模型不会听、或超限的音频 | 转写。全文放得下是文件（带时间戳的文本，标明来自语音识别）；放不下是文件夹（分段的文本） |
| 模型不会看、或超限的视频 | 文件夹：全部语音的文字加分段的帧（§3.3） |
| Office | 先转成 PDF。PDF 能直接给当前模型就是文件，否则同下一行 |
| 模型不会读、或超限的 PDF | 文件夹：每页的文本和页图（现状的目录） |
| 归档、不认识的格式 | 失败，说明原因 |

产物放在哪里由工作流决定。系统自带的工作流沿用现在的缓存：步骤缓存 30 天，本地文件夹只是它的展开，删了可以重建。企业的工作流可以把产物放进自己的永久知识库。内核只要求拿回来的文件或文件夹当前调用者读得到。

转换用的参数（页图的 dpi、每段几帧等）是工作流定义的默认值，企业可以改。工具不再持有这些环境变量。

### 3.3 长视频和长录音的文件夹

沿用长 PDF 目录的做法（设计 §4.7）。

- 语音：音轨切段后逐段转写，带时间戳，合成全文。超过转写模型时长上限的录音也靠切段解决。
- 画面：按时间分段，每段抽若干帧。现在一次最多 64 帧，长视频要像 PDF 的 200 页窗口那样分窗口跑。
- 本地布局：`README.md`、`index.tsv`（每段的时间范围、这段语音的开头、帧文件名）、`transcript.txt`（带时间戳的全文）、`segments/0001.txt`、`frames/0001-00m12s.jpg`、`manifest.json`、`.complete`。
- 长录音是没有画面的同一种文件夹。

分段长度和每段帧数先按“每分钟一段、每段 4 帧”做，实施时用 2 分钟、20 分钟、1 小时三段真实视频量过文件夹大小和耗时再定。

### 3.4 AgentLoop：读文件夹

- 先对文件夹做一次同样的机械判断（P2）：全部文字和图片加起来在当前模型的上限内，就整包一次推理，不开工具。模型不会读 PDF 时的一份 8 页文档、不会看视频时的一段 30 秒视频都属于这种。放不下才往下走。
- 不新增组件。`llm_understand_media` 做推理用的本来就是一个 xllm Run（现状第 17 条），现在关着工具、只推理一次。读文件夹时把工具打开，让这个循环继续跑。`llm_explore` 已经是这样开的（`tools: Some(true)`，最多 16 轮）。
- 工具是只读的 `exec`（`ls`、`grep`、`cat`）和 `read_file`。要看某一页、某一帧时，循环通过 `exec` 再调 `llm_understand_media` 这个命令本身，不用给它加新的工具。
- 模型用 `llm.media`。请求带工具，路由会按 `tool_call` 选。文件夹里的页图、帧是图片，对它们的调用走 `llm.vision`，而且都能直接给，不会再起一层循环。
- 钉住的提示词告诉它文件夹怎么组织（`README.md`、`index.tsv`）、要按页码或时间给出处、没看过的部分不能说看过。
- 上限：工具调用轮数（先和 `llm_explore` 一样 16 轮）、内部调 `llm_understand_media` 的次数、总输出 token。超了就带着已有的发现结束，并说明没看完。具体数值按 V5、V7 的实测定。
- 嵌套深度定为 2：AgentLoop 里的调用只接受文件夹里的文件，不能再起 AgentLoop。设计 §6.3 的“深度上限 1、旁路不开工具”相应改掉。
- 结果里给出文件夹的路径。调用方 Agent 之后再问同一份资料时，把这个路径交给 `llm_understand_media`，直接进 AgentLoop，不再进工作流；它也可以自己翻文件夹（11-07 定的用法保留）。

### 3.5 语音条退路跑通后

1. 平时不变：宿主转写，Agent 直接用文字，不调 `llm_understand_media`。
2. 转写对不上时，Agent 跑 `llm_understand_media <录音> --goal "语音识别听成了‘…’，和对话对不上。对话在谈 …。说话的人实际说了什么？"`。
3. 当前模型会听：录音直接给，模型给出它听到的话，听不清的地方标出来。
4. 当前模型不会听：工作流转写成文本文件，推理后的结果里写明这只是语音识别的文字。Agent 不再试，请用户重说或打字。

## 4. 任务

### AICC

**U1 能力项。** 新增 LLM “能听音频”的能力项 `audio_understand`，和已有的 `video_understand` 一起进 `PASSED_FEATURES`（[aicc_krpc.rs:76](../src/frame/aicc/src/protocol/aicc_krpc.rs#L76)）和 [AICC.md](../design/aicc/AICC.md) 的能力表。协议客户端在 `supported_features` 里声明自己能编码哪一种：Gemini 两个客户端声明音频和视频；Qwen Responses 声明视频，音频看 U3；其余先不声明。

**U2 模型的输入上限。** 按现状第 13 条的写法，给模型元数据加每类输入的上限，例如 `document.max_input_bytes`、`document.max_input_pages`、`audio.max_input_bytes`、`audio.max_input_duration_seconds`、`video.max_input_bytes`、`video.max_input_duration_seconds`，图片的尺寸和字节上限同理。`route_resolve` 的返回里带出当前模型的这组上限。

填数规则：
- 每个模型对着 Provider 的文档核对，并用真实的录音、视频、PDF 各调一次，不凭印象填。
- 数字填的是“经我们的协议客户端实际送得进去的大小”。AICC 现在只会内联，所以先填各家内联请求的上限。以后接了某家的文件上传接口，再把那家的数字调大（§7）。
- 改完元数据跑 config-feed lock。

**U3 协议客户端编码。** 音视频用 `AiContent::Document` 承载，MIME 决定类型（Q3）。
- 把这条约定写进 AICC 文档，现在只存在于 Gemini 客户端的代码和测试里。
- Qwen Responses：音频 Document 按它的文档编码（视频已有）。
- Chat Completions：只有当 U2 核对出有模型靠它听音频时，才给 LLM 绑定加 `input_audio`。
- 没声明能力的协议收到音视频 Document 时在本地拒绝。Claude Messages 现在会原样发出去，要改。

**U4 资源上限改成跟模型走。** AICC 收资源时按当前模型的上限（U2）判断，不再用固定的单个 32 MiB、合计 64 MiB。AICC 自己只留一个保护内存的总量上限（P5），做成设置项，不再是代码常量。默认值要足够大：取元数据里已知模型最大输入上限的 10 倍，平时碰不到。

### 工作流

**U5 一条入口定义。** 新增系统定义（暂名 `media.understand`），输入输出按 §3.2。probe 之后用分支节点按类型和当前模型的能力分流。现有四条定义的步骤并进来；DSL 不能在定义里调另一条定义，所以是把步骤写在一起，不是引用。`media.page` 不动。长文档分窗口现在在工具里，按图也应该在工作流里；DSL 的循环能不能表达，实施时核对，表达不了就先留在工具里并记下来。

**U6 转写进工作流，长视频和长录音建文件夹。**
- 转写成为工作流的步骤，调 `service::aicc.audio.asr`，带时间戳。同一段录音的转写结果要能复用，不转第二次；现有的步骤缓存对调服务的步骤够不够用，实施时核对。
- 新增切音频的函数（ffmpeg），长音轨切段后逐段转写再合并。这就是设计 §9 里一直没交付的 `media.audio`。
- `extract_frames` 加按时间分段的策略；长视频分窗口跑，manifest 合并（PDF 已有 `merge_range`）。
- `build_catalog` 的视频、音频 manifest 加分段和转写条目。

**U7 企业替换工作流。** 内核跑哪条定义由环境变量 `LLM_UNDERSTAND_MEDIA_WORKFLOW=<定义 id>` 决定，不设就是系统自带的那条。变量由 runtime 注入，来源是 OpenDAN 的一个设置项（P4）。“一律进工作流”的开关放在同一处（P3）。界面以后再做。输入输出的约定（§3.2）写进 workflow 的文档，并给一份示例定义：带一个审计步骤，产物另存一份到指定位置。

### agent_tool

**U8 两个用途。** 图片用 `llm.vision`，其余（含 AgentLoop）用 `llm.media`。`--model` 照旧优先。改常量、`USAGE`、测试 `default_model_alias`。这一项不依赖别的，可以先做。

**U9 内核按图重写。** 流程就是 §0 那段。删掉：
- `prepare_media_content` 的决策表和各类型的 `prepare_*`；
- `transcribe_audio`；
- `plan_pages` 和它周围的选页、额度分配、检索词翻译（`pipeline.rs` 的大部分、`terms.rs` 整个）；
- 为了数页数先跑一次 `page_range: [1]` 的做法；
- 直传阈值、转换参数对应的 `LLM_UNDERSTAND_MEDIA_*` 环境变量。

保留：输入解析（`zone_file.rs`）、把文件夹展开到本地（`catalog.rs`）、一次推理的旁路、结果和 `details`。`media_decision` 改成记录“直接给 / 文件 / 文件夹”和原因。`details.coverage` 现在由工具按选页结果填；改成 AgentLoop 之后由它在报告里说明读了哪些部分，工具不再能机械地算出来。

**U10 AgentLoop。** 按 §3.4：产物是文件夹时先判断整包放不放得下，放得下就一次推理；放不下，同一个 xllm Run 把工具打开。输入是文件夹路径时（之前的调用返回的）直接进这里。`--pages` 保留为“把这几页直接给模型”的简写，视频加一个按时间段的对应写法。实施时确认两件事：
- 循环里的 `exec` 在 PATH 上找得到 `llm_understand_media`（工具进程的环境是继承下去的，预期找得到；找不到就用工具自己的可执行文件路径）。
- 开了工具以后，最后的报告仍能按现在的 JSON 结构给出（现在的 Run 是 `json_schema` 加关工具，两者同时用没试过）。

**U11 视频和录音文件夹的本地展开。** 按 §3.3 的布局，沿用 `catalog.rs` 的写法（先写临时目录再改名、`.complete`、总量上限、删了可重建）。

**U12 结果里说明模型是怎么听的。** 输入是音频、拿到的是转写文件时，在给 Agent 的结果正文里加一行，说明这是语音识别的文字，当前模型不接受音频。现在这类信息只在 `details` 里，Agent 平时看不到。

**U13 内置提示词。** 音频直接给时的规则：先逐字写出听到的话；听不清的词标出来，不补全；写明语言；人声以外的声音只在 goal 问到时写。现有的规则 5（听得清的才算 Observed）保留。AgentLoop 的提示词见 §3.4。

**U14 `llm_explore` 默认用途改成 `llm.find`**（Q9 已定）。[llm_explore.rs:55](../src/frame/agent_tool/src/llm_explore.rs#L55)。

### 语音条和 Agent

**U15 提示词。** `chat_route.toml`、`groupchat_route.toml`、`ui_core/SKILL.md`：
- goal 里写上语音识别听成了什么、对话在谈什么。
- `llm_understand_media` 的结果说模型没有听到录音，或者听了仍听不清时，请用户重说或打字，不再试第二次。
- 手册里对音频、视频、长文档的描述改成新的行为。

### 文档

**U16 设计文档同步。** [LLM Understand Media](../design/llm_context/LLM%20Understand%20Media.md)：开头放 owner 的流程图；§2.1、§4.3、§4.4（删掉路由表，改成两个用途）、§4.5.1 的分工表、§4.5.2（入口定义）、§4.6（整节改写成 §3.1 的机械判断）、§4.6.5、§4.7（改写成 AgentLoop，加视频和录音的文件夹）、§6.3（深度 2）、§9（“能力信息选路”“辅助视觉模型降级”“`media.audio` family 未交付”“视频按时间段检索”“全篇总结分批汇总”“嵌套 `llm_*`”几行）。

### 顺序

1. U8、U14：改默认值，独立，小。
2. U1–U4：AICC。
3. U5、U9 里“判断 + 工作流 + 文件”这一半：音频、短视频、图片、能直接给的 PDF 先走通。跑 V1–V4，语音条退路在这一步就能用（U12、U13、U15 一起）。
4. U10：AgentLoop 替换选页逻辑。跑 V5、V7。
5. U6、U11：长视频、长录音的文件夹。跑 V6。
6. U7：企业替换入口。跑 V9。
7. U16 随各步更新。

## 5. 待定问题（已全部答复）

P1（AgentLoop 在哪里跑）已答：在工具内部，就是 `llm_understand_media` 自己的循环（§0.1）。

**P2 小文件夹要不要一次推理。** 图上文件夹一律进 AgentLoop。但有些文件夹很小：模型不会读 PDF 时的一份 8 页文档，模型不会看视频时的一段 30 秒视频。整个文件夹的文字和图片一次就放得下。
- A（建议）：对文件夹再用一次同样的机械判断，整包放得下就一次推理，放不下才进 AgentLoop。小文件夹保持现在一次调用的速度和花费。
- B：一律 AgentLoop，内核少一个分支。

> 按你的建议

**P3 能直接给的文件不经过工作流。** 这是图的直接结果。对企业来说，直接给模型的文件不过它的流程，也进不了它的知识库。建议：给企业的设置里留一个“一律进工作流”的开关，默认关。打开后机械判断恒为“不能”，由企业的工作流自己决定原样放行还是转换。

> 好

**P4 企业怎么指定自己的工作流（原 N3）。**
- A（建议）：第一步只做环境变量 `LLM_UNDERSTAND_MEDIA_WORKFLOW=<定义 id>`，由 runtime 注入，来源是 OpenDAN 的一个设置项。P3 的开关放在同一处。界面以后再做。
- B：做成 workflow 服务里的一个绑定，所有调用方都经它解析。更正规，但 workflow 要多一个机制。

> 按你的建议

**P5 AICC 自己还留不留上限（原 N4）。** 上限跟模型走以后，AICC 仍然把整个文件读进内存再内联。
- A（建议）：只留一个保护自身内存的总量上限，做成设置项，默认值比各模型的上限都高，平时碰不到。数值按内存实测定。
- B：完全不留。

> 按你的建议，这个应该足够大（比已知的最大的模型处理能力大个10倍）

**P6 宿主的预转写要不要也走工作流（原 N5）。** 改了以后，Agent 退到 `llm_understand_media`、模型又不会听时，转写能命中缓存；企业的流程也能覆盖语音条。代价是投递路径多依赖一个服务。建议：本单不做，先看 V8 的账。

> 按你的建议

## 6. 验证

单测：
- agent_tool：机械判断，用假的模型能力和上限覆盖“会 / 不会” × 音频、视频、PDF、图片 × 上限内外；对“文件”“文件夹”“失败”三种工作流结果的处理；小文件夹整包一次推理；“一律进工作流”开关；AgentLoop 的上限和嵌套深度。
- workflow：入口定义的分流；切段转写的合并；视频分窗口的 manifest 合并。
- AICC：各协议客户端对音频、视频 Document 的 wire 快照；没声明能力的协议在本地拒绝；`route_resolve` 带出能力项和上限；资源检查用的是模型的上限；保护自身的总量上限读的是设置项。

DV（`test/jarvis_media_dv`，真实模型）：

| # | 场景 | 通过标准 |
| --- | --- | --- |
| V1 | 现有的全部场景（图片、PDF、视频、`voice_note_webm`、`voice_note_m4a`） | 仍通过。每一步重构后都先跑这一条 |
| V2 | 对没有人声的 `audio_sfx.wav` 跑 `llm_understand_media --goal "这是什么声音"`，`llm.media` 分别配成会听和不会听的模型 | 会听：描述出蜂鸣和敲击。不会听：结果写明只有语音识别、模型没听到录音，不编造 |
| V3 | 转写对不上的语音条 | Agent 调了 `llm_understand_media`，并答对录音里的问题。素材要先实测挑：一段 ASR 稳定听错、模型直接听能听对的录音（例如夹英文术语的中文）。挑不到稳定的，就在回放里给一条带错误转写的投递，协议本来就允许 `delivery.transcript` 由宿主给出 |
| V4 | 短视频 `video_fresh.mp4`，`llm.media` 分别配成会看和不会看的模型 | 两次都答对；记录两者的差别和 token |
| V5 | 403 页的 dk10000.pdf（11-07 复盘用的那本），问一个答案在后半本的问题 | AgentLoop 找到并答对，给出页码。和现在的选页逻辑对比：答对与否、调用次数、token、耗时 |
| V6 | 一段 20 分钟以上、有人说话的视频 | 建出文件夹：全文转写带时间戳，帧按段分布。问一个只在后半段出现的内容，答对并给出时间。第二次问别的问题，转换全部命中缓存 |
| V7 | 8 页、30 页、60 页的 PDF 各一份，模型收得下 | 直接给，答对。记录 token，和现在走目录的做法对比。再把模型换成不会读文档的：8 页的整包一次推理，60 页的进 AgentLoop，都答对 |
| V8 | 记账 | 记下只转写（V1）和转写加直接听（V3）每条语音的输入 token，以及重复转写的次数和费用，写回本文 |
| V9 | 把入口换成带审计步骤的示例定义 | 每次进工作流的调用都留下记录，产物另存了一份；示例定义拒绝某一类文件时，Agent 收到原因，模型没有被调用。再打开“一律进工作流”：本来能直接给的文件也经过这条定义 |

发布测试计划（[ai-ext.md](../test/release_test_plan/cases/ai-ext.md)）：
- AI-50.3 和 AI-50.4 的第三条（听不清的语音，Agent 说没听清、不乱答）必须仍然成立。模型直接听了以后更容易“猜一个”，U13 的规则就是防这个。
- 加一条用例：转写错、但录音听得清，Agent 答对。

12-04 晚上本机 Zone 的 verify-hub 所有调用都报 `Key not exist: devices/verify-hub/doc`，语音条的 DV 因此没跑。跑本单的 DV 前先确认它恢复了，或者在 PVE 的 Zone 上跑。

## 7. 不在本单，以及记下的风险

不在本单：
- 接 Provider 的文件上传接口。接了以后，U2 里那家模型的上限才能从“内联请求的上限”调到模型真正的上限，更大的视频才能直接给。在那之前，超过内联上限的视频走文件夹。
- 把超限的视频压成一个小一些的视频再直接给。现在超限一律建文件夹。
- Excel（设计 §4.6.5，延后）。
- 语音条那一侧的遗留：Telegram 语音不带 `voice` 元信息所以不转写；群里用语音叫 Agent 的名字不触发。
- 由宿主直接用 `llm.media` 代替 `audio.asr` 做转写。owner 已定平时用转写省 token。
- 宿主的预转写改走工作流（P6）。先看 V8 的账，重复转写花得多再做。

风险：
- AgentLoop 取代选页逻辑后，同一份长文档的一次提问会变成多次模型调用。花费和耗时怎么变，要 V5 量出来才知道；上限定得太紧会答不全，太松会贵。
- 企业配置的工作流可以被 Agent 绕开：它可以改环境变量，也可以用别的工具把文件直接交给 AICC。要做到“所有送给模型的输入都过企业的流程”，得在 AICC 那一层拦。按“先能力再安全”，本单只提供替换入口。
- 企业自己的定义属于用户定义，以 workflow 服务的身份执行，可以读调用者本来读不到的对象。这是设计 §10.4 记下的已知风险，owner 当时决定暂不处理；入口可替换以后，它的影响面变大。
- 内核重写改的是每一次调用都走的路径，V1 要把现有场景全跑一遍。
