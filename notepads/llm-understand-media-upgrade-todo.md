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

## 8. 实施记录（2026-12-05）

状态：U1–U16 已实施，未提交。本机 Zone 已部署（AICC、workflow、agent_tool、aios 镜像，含 §8.4 的全部修复）。

### 8.1 落点

- 机械判断：`buckyos-api/src/media_fit.rs`（`direct_verdict`、`folder_verdict`、`ModelMediaProfile`），工具和 `media.plan` 共用。`features::AUDIO_UNDERSTAND`、`RouteResolveResponse.{input_limits, input_mime_types}`、`MediaEntryKind::Segment`、`MediaWhere.end_ms`。
- 内核：`agent_tool/src/llm_understand_media/flow.rs`（路由、判断、工作流、文件 / 文件夹）、`agent_loop.rs`（U10）、`catalog.rs`（U11，视频和录音的布局）、`pipeline.rs`（只剩跑 Run 和读对象）；`terms.rs` 删除，选页逻辑和 `details.coverage` 删除。
- 工作流：系统定义只剩 `media.understand`（`defs/media.understand.json`），旧的四条删除；企业示例 `src/kernel/workflow/examples/media.understand.enterprise.json`；说明在 `design/workflow/media understand entry.md`。
- U7：`AgentSettings.media_understand {workflow, always_workflow}`；opendan loader 启动时和设置变化时写进 libopendan 的进程级变量表，session 绑定 runtime 时带上（`session_env_vars`）。
- U15：`chat_route.toml`、`groupchat_route.toml`、`ui_core/SKILL.md`。U16：设计文档 v0.8。发布测试计划加 AI-50.5（`question-misheard` 样本，e2e 用例）。
- V3 的回放：`src/frame/lib_opendan/tests/voice_replay.rs`（真实模型，`--ignored`），录音在 `tests/fixtures/voice_replay/`。

### 8.2 和正文不同的地方

1. 长 PDF 的 200 页窗口留在内核，不在定义里：DSL 的 for_each 体只能是一个步骤，一个窗口是四步。内核用下一个 `page_range` 再跑同一个入口定义，再 `merge_range`。视频、录音在一个 Run 里分段。
2. AgentLoop 不用 `json_schema`：开着工具时同时用它没在各 provider 上验证过。提示词要求最后给 JSON 报告，按宽松 JSON 解析；最后一条是散文时整段作为结论，置信度 `Uncertain`。
3. 嵌套调用的上限是 24 次（`LLM_UNDERSTAND_MEDIA_CALLS` 计数文件），工具轮数 16。都是先定的数；V5、V6、V7 的 AgentLoop 都在 2–4 次模型调用内答完，没碰到上限。
4. 推理钉住 `route.resolve` 选中的 exact model，判断和推理用同一个模型。`--model` 给的是 exact model（带 `@`）时，`route.resolve` 不收，改从 `models.list` 那一条的能力和上限描述它。路由查不到时用逻辑名推理，但什么都不直接给。
5. 工具进程读不到时长、页数（不下载整个文件）：音频、视频按最低码率推时长上界，PDF 模型写了页数上限时一律交给工作流，`media.plan` 精确 probe 后放得下就交回原件（多一个 capabilities + plan 的 Run，约 2 秒）。
6. 设置变化后，已绑定 runtime 的 session 不会立即拿到新变量，下次绑定时才生效。
7. 图片：模型只写了字节上限、没写长边或像素上限时（Gemini、grok），字节在内就直接给。整包判断里图片张数不超过模型写的 `max_images`，没写时不超过 AICC 一次调用收的 16 个文件。这两条是我定的，见 §8.6。

### 8.3 DV 结果

本机 Zone（test.buckyos.io）。`llm.vision` = `gpt-6.1-terra:reasoning-low@codex-proxy`（不会听、不会看视频，文档 100 页 / 49 MB 内）；`llm.media` = `gemini-4-hydrogen:reasoning-low@gemini-default`（会听、会看、会读文档）；`audio.asr` = `gemini-3.5-transcribe`。工具直接跑时以本机设备身份（`system:buckycli`）；Agent 的场景用新建的 Agent `mediadv`。

| # | 结果 | 记录 |
| --- | --- | --- |
| V1 | 通过，`image_ocr` 除外 | 部署后的最终版本、`mediadv`、judge 用 `llm.chat`：`image_describe`、`audio_sfx`（两步）、`voice_note_webm`、`voice_note_m4a`（各两步）、`matrix_audio_to_text`、`matrix_video_to_text`、`document_read_and_export`（两步）全过（后两个在修完 harness 后重跑）。`image_ocr` 失败：`llm.vision`（gpt-6.1-terra）把 `BUCKYOS-DV-4827` 读成 `6UCKYOS-0U-4827` / `BUCKYOS-0V-4827`；同一张原图直接给 `llm.media`（Gemini）读对。改前的内核图片也是原样给 `llm.vision`，不是本单引入的。`_finance` 的用量审计失败与本单无关（本地配置写的调用方是 `mediadv`，实际是 `mediadv.test.buckyos.io`；Jarvis 没把 DV 的 trace id 带进 AICC 用量） |
| V2 | 不会听：通过。会听：部分通过 | 不会听（`llm.vision`）：录音走工作流转写，转写是 `(no speech recognized)`，结论是“提供的只是语音识别结果，没有录音本身，无法判断”，不编造。会听（`llm.media`）：直接给，答“连续的电子提示音”，问逐一列出时答“四声蜂鸣”。样本里有三声 50 毫秒的低频敲击（1.00、2.35、3.55 秒）和底噪，三次都没提到：是模型没听出来，管线把原件给到了 |
| V3 | 通过（回放） | 先实测挑素材：TTS 的“航班号 CA1519”、夹英文术语的中文、加噪声的各版本，ASR 每次都转对，挑不到稳定听错的。改用回放 `voice_replay.rs`：真实录音 + 宿主给的错误转写（“韩版号 C 一五一酒”）。Agent 调了一次 `llm_understand_media`（goal 写明转写的原话和要核对的点），答“CA1519”。另一条是噪声录音 + 残缺转写（“把那个……发给……嗯……三号那个”）：Agent 听了一次，得到“只有噪声、听不出人声”，回复请用户再说一遍或打字，没有照残句去做（AI-50.3 / 50.4 的第三条） |
| V4 | 通过 | 会看（`llm.media`）：直接给，1 次调用，输入 1,565 / 输出 732 token，6 秒。不会看（`llm.vision`）：转成文件夹（转写 + 4 帧），整包一次推理，输入 3,654 / 输出 293 token，10 秒（含转换）。两者都按时间顺序说出花苞到绽放；直接看的描述更细（颜色、镜头），抽帧的只有关键状态 |
| V5 | 通过（缺旧逻辑对比） | 403 页、272 MB，超过模型 49 MB 的文档上限 → 文件夹 → AgentLoop。答“SPECIES OF BIRDS 在书第 328 页（PDF 第 330 页）”，列了五种鸟，对。4 次模型调用，输入 11,296 / 输出 726 token。总耗时 410 秒，其中第一次转换约 6 分半（1–200 页 2 分 56 秒，201–400 页 3 分 23 秒，401–403 页 14 秒）。和旧选页逻辑的对比没做：旧逻辑和它的四条定义本单已删，本机 workflow 服务只剩 `media.understand`，要对比得在另一个 Zone 上装旧版本 |
| V6 | 通过 | 自制 22 分 38 秒的讲座视频（44 段 TTS 旁白，每段一张幻灯片），问只在第 34 段（17:00）出现的事实。`llm.vision`：文件夹 → AgentLoop（92 帧超过 16 张），答“1911 年 10 月 11 日换成煤油灯罩，商人 Oscar Lindquist（原文 Oskar Lindqvist，ASR 的拼法），32 克朗，约 17:00”，对。冷启动：转换 27 秒（23 段转写并发 4，17 秒；抽帧 7 秒），总 37 秒，2 次模型调用，输入 6,574 token。`transcript.txt` 每段带 `[mm:ss]`，帧从 0:07 到 22:23 每 15 秒一张。第二个问题（第 7 段讲什么、幻灯片上写了什么）：转换 1 秒全部命中缓存，`audio.asr` 0 次；AgentLoop 嵌套看了 2 帧，读出幻灯片文字 |
| V7 | 通过 | 直接给（`llm.vision`，kind 是 file：工具读不到页数，交工作流精确判断后交回原件）：8 页答对，输入 9,616 token；30 页答对（第 23 页），32,841；60 页答对（第 47 页），64,612。换成不会读文档的 gemma：8 页本该整包一次推理，实际进了 AgentLoop，因为 gemma 的元数据没写图片字节上限，整包判断要求写了才算（§8.6）；3 次调用，输入 11,214 token，29 秒，答对。60 页进 AgentLoop，3 次调用，输入 10,924 token，33 秒，答对（第 47 页）。按 §8.6 第 6 条改完后（本机 Zone 已部署），把本机设备身份自己那层的 `llm.vision` 临时指向 gemma 重跑 8 页：整包一次推理（kind 是 folder），1 次调用，输入 11,644 / 输出 188 token，12 秒，答对（第 6 页）；同一份文件进 AgentLoop 时是 3 次、11,305 / 694、26 秒。跑完已恢复默认路由。用精确名（`--model gemma…@gemini-default`）时仍进 AgentLoop，见 §8.6 第 6 条 |
| V8 | 已记 | 见 §8.5 |
| V9 | 部分通过 | 见下 |

V9：用 devtest 的身份（control-panel）提交示例定义并以同一身份跑工具（Agent 的身份跑不了别人提交的用户定义，见 §8.6 第 4 条）：

- 打开“一律进工作流”、用系统定义：本来能直接给的图片经过 `media.understand`（Run `t-b239dabd…`），交回原件后一次推理，答对。
- 示例定义拒绝录音：打开开关用 `llm.media`（本来能直接听），以及不打开开关用 `llm.vision`（本来就要转写），两次都返回 “this organization does not send recordings or videos to models (the model was not called)”，这段时间 AICC 没有模型调用。
- 每次调用都留下一个 Run（`list_runs` 按定义可列）。
- 产物另存：失败。`keep_*` 步骤用的 `service::kb.store` 没有 adapter，Run 在这一步报 `executor_namespace_not_implemented`；示例本来就是留给企业换成自己的存储，要 owner 定（§8.6 第 4 条）。
- 跑 V9 时发现示例本身有错：它按 `plan.output.path` 分流，模型能原样收下的录音走 `original`，被另存后放行，没被拒。已改成先按 `plan.output.kind` 过一个 `policy` 分支（录音、视频一律拒），其余再按 path；单测补了这一条。写定义时要注意：一个节点被两个分支都指到时，会等两个前驱都完成，所以 `audit` 里录音、视频那三条路径改指 `refuse`（经过 `policy` 后到不了）。

### 8.4 DV 中发现并修了的问题

1. `--model` 给 exact model 时路由查不到，什么都不直接给：见 §8.2 第 4 条。
2. 直接听了录音，模型却说“只拿到了转写”：报告规则第 7 条改成“转换过的材料前面一定有一行说明；没有说明的就是原件，原样给的录音是听过的，不是转写”。
3. Gemini 转写没有人声的录音时返回没有 outputs 的结果，AICC 报 “response has no outputs”，整个转换失败。AICC `protocol/gemini.rs`：转写正常结束但没有输出时，当作空转写。
4. 工作流在 tick 里直执行 AICC 调用，转写期间占着 Run 的锁，读 Run 的请求 15 秒超时。22 分钟的视频转写要 17 秒，工具的 `get_run_output` 因此报错退出（Run 本身是成功的）。当时工具这边先改成传输层超时当作 Run 忙、等到总期限；按 §8.6 第 3 条在服务端根治后，这个绕法已删掉。
5. 在 OOD 本机以设备身份跑工具时，AgentLoop 里嵌套的 `llm_understand_media` 全部登录失败（“Zone id is not valid”）。原因：shell 工具把父进程的会话当作 AppClient token 借给子进程，而父进程是内核服务身份。AgentLoop 给嵌套命令的 shim 在父进程没有 token 时去掉借来的 token，让它也用设备身份登录。Session 里（容器内）父进程本来就是 AppClient，不受影响。部署后用装好的版本重问 V6 第二问，嵌套看帧读出了幻灯片。
6. 本机 Zone 的 AICC 设置里三个 Provider（codex-proxy、fal-default、gemini-default）还留着已删的 `protocol_adapter_id` 字段，AICC 启动即崩溃循环。按 8cde71b83 的新格式手工删掉了该字段（改的是本机设置，没有代码改动；别的 Zone 升级也会碰到）。
7. `test/jarvis_media_dv` 的修复：附件要包成 FileObject 才能发；judge 的 `response_format` 要嵌在 `json_schema` 下；judge 回复的 `content` 现在是数组，原来只读字符串，读出来是空的；回复等待把 Jarvis 的占位消息（i18n 的 `outbound.accepted`）当成了回复，judge 看到的是“收到，开始处理…”；judge 只拿到回复，没拿到用户发的东西，凡是“答案来自附件”的检查项都判不了——现在把本会话已发素材的说明（`ASSET_DESCRIPTION`，小文本素材连同原文）交给 judge，语音条和视频素材的说明写明了内容；导出步骤要的是 Markdown 或 PDF，期望却是 `text/`，而附件只按文件名匹配、`text/` 没有对应的扩展名，永远匹配不上，改成 `document/`（md、txt、pdf）。

### 8.5 V8 记账

| 场景 | 每条语音的模型调用和 token |
| --- | --- |
| 只转写（V1 的 `voice_note_webm` / `m4a`，3.5 秒） | 宿主 `audio.asr` 一次，输入约 90 / 输出约 10 token；转写进 Agent 的提示词约 15 token |
| 转写 + 直接听（V3，7.5 秒） | 宿主 `audio.asr` 一次（7.5 秒约 190 token）；`llm_understand_media` 直接给 `llm.media` 一次，输入 1,353 token（其中音频约 230，其余是提示词），输出 564；Agent 多了约 3 轮主模型调用，每轮输入约 1 万 token |
| 重复转写 | `llm.media` 会听时，Agent 回去听不会再转写。`llm.media` 不会听时（V2），工作流再转写一次（4 秒约 130 token），同一段录音再问命中步骤缓存，不再转写 |

结论：多听一次的花费主要在 Agent 多出来的几轮，不在听那一次；重复转写的量很小（每秒约 25 token）。P6 不做的建议成立。费用：AICC 对这几个模型返回的 `cost` 都是空，只能按 token 记。

### 8.6 待 owner 定（12-05 owner 已答，结论跟在各条后面）

1. AICC fork 自己做的改动：出站请求上限从 32 MiB 改成各协议客户端自己的上限（Claude 128 MB、OpenAI 100 MiB），影响所有走这两个客户端的 Provider，包括 SN 和 OpenRouter，它们的实际上限没人核过。**定：接受。**
2. Gemini 内联请求的上限：文档里 100 MB 和 20 MB 两种说法都有，元数据用了 100 MB，没用超过 20 MB 的真实请求验证。**定：用 100 MB。**
3. 工作流 tick 里直执行 AICC 时占着 Run 的锁：转写期间对这个 Run 的读和 `cancel_run` 都要等。工具这边已经绕过（§8.4 第 4 条），根上要不要改 orchestrator 让 adapter 调用不占锁，要你定。**owner 问锁是不是按资源、现在什么粒度。** 粒度是每个 Run 一把锁（`RunHandle.state: Mutex<RunRecord>`），不同 Run 互不影响；问题在锁的范围：`direct` 的 adapter 步骤（`service::aicc.*`）在 tick 里 await，for_each 也要等全部分片做完（V6 的 23 次转写约 17 秒），整段都占着锁。原生函数（ffmpeg、抽帧）交给 LocalThunkRunner、回执再进锁，不占。建议让 adapter 调用像 thunk 一样在锁外跑、结果走回执。**定：一起改（workflow 服务用的人还少，靠真实场景推进改进）。** 已改：tick 只把直执行调用记进 Run 的 `pending_calls`、步骤标 running；driver 放开锁之后调 adapter，结果拿锁回填（`handle_direct_result`），失败照常重试；for_each 的直执行分片同样，最多 `concurrency` 个在途，回来一个补发一个；取消后在途调用自己跑完、结果作废。Run 只在内存里，不涉及重启恢复。`get_run_graph` 多了 `pending_calls`。工具里的绕法删掉。workflow 新增 3 个测试（服务端：调用在途时读和取消 Run 都不等它、晚到的结果不改状态；driver 跑完直执行步骤；orchestrator：只记不调、只发一次、失败重试），既有测试改用 `settle` 辅助函数在 tick 后把调用跑完。executor list.md、workflow service.md、wokflow engine.md、media understand entry.md 同步。本机 Zone 已部署后实测：没缓存的 22 分钟视频交 `llm.vision`，转换 25 秒、答对；转换期间每秒读一次 Run 的图，14 次读在转写调用在途时（最多 4 个同时），最慢 72 毫秒，`list_runs` 最慢 44 毫秒。
4. 企业换入口（U7）在真实环境里用不起来的四条，详见 `design/workflow/media understand entry.md` §7：没有另存的 adapter；用户定义只有提交者能跑（管理员提交的，Agent 跑不了）；用户定义的产物不登记给请求者；变量里写的是记录 id。第 2、3 条可以一起解决，但会放大设计 §10.4 的风险。**定：企业级是设计上留的口子，这个版本是 desktop 版，不处理，记录在此。**
5. `media_fit` 的两条（§8.2 第 7 条）：只写字节上限的模型直接收任意尺寸的图片；没写 `max_images` 时按 16 张算。另外 `max_images` 在 AICC 里已经是“生成图片张数上限”，`media_fit` 拿它当“一次调用输入图片张数”，OpenAI 的模型因此都没写；改名（如 `image.max_input_count`）要改 buckyos-api。**定：两条规则照现在的。** 改名没说，没动。
6. gemma 等没写图片字节上限的模型：整包判断要求写了才算，所以小文件夹也进 AgentLoop（V7 的 8 页）。要么补元数据，要么放宽这条规则。**定：用 AICC 的保护上限。** 已改：模型没写某类字节上限时按整个请求的 `request.max_input_bytes` 判断；LLM 路由的 `route.resolve` 总带出它，并且也压在 AICC 保护上限（`max_call_resource_bytes`，默认是已知最大上限的 10 倍、不低于 640 MiB）之下，和执行时 AICC 对这一类的约束一致。改在 `media_fit.rs`（`within_bytes`）和 AICC `inference.rs`（`llm_route_input_limits`、`call_resource_guard`），AICC.md、LLM Understand Media.md §4.6/§4.7、media understand entry.md 同步。V7 的 8 页已按别名重跑通过。精确模型名不走 `route.resolve`（它按设计只收逻辑路径，buckyos-api 有测试锁定），工具从 `models.list` 读元数据，里面没有整个请求的上限，所以用精确名时仍是原来的严格判断；工具的帮助只写别名，生产不传精确名，就没为它扩 AICC 的接口。

### 8.7 测试

- `cargo test`：workflow 124 过；aicc 1076 过；buckyos-api 517 过；agent_tool 382 过、3 个 `grep_tool` 失败（本机 PATH 上没有 `rg`，与本单无关）；opendan 单线程下只剩 `browser::screen_tests::what_pages_show_outside_themselves_is_asked_of_the_screen` 稳定失败（浏览器代码本单没动，没在干净的 HEAD 上确认）；libopendan 大部分过，失败的 10 个在本单没动的地方：`state::registry` 的并发预留（单独跑也失败，锁 `Busy`）、`plan_simple_async` 6 个、`session_runtime` 2 个和 `runtimes` 1 个（node runtime 的 “executor describe target changed”）；本单在 libopendan 只加了一张变量表，测试里是空的。这些没在干净的 HEAD 上确认，跑的时候本机 Zone 和 DV 在同时跑。
- 真实模型：`cargo test -p libopendan --test voice_replay -- --ignored --nocapture --test-threads=1`，2 过。
- 没验的：U7 经 OpenDAN 设置注入变量只有单测，没在 Agent 上跑过；V5、V7 和旧逻辑的对比。
