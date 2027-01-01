# AI OS 概述

AI OS 是 BuckyOS 里让 Agent 成为一等公民的那部分：Agent 怎样运行，怎样调用模型，能使用哪些工具，在哪里和人一起工作，又怎样和别的 Agent、别的人通信。这篇文章是它的总览，分五节介绍 Agent Loop、AICC、Agent 工具、AiWorkspace 和 Agent 网络，每节只讲是什么、为什么，细节链接到各自的文章。读者是第一次接触 BuckyOS AI 能力的工程师和开发者。读完以后，你应该知道这五部分各自解决什么问题、实现在哪里，以及接下来该读哪篇。

## 为什么需要 AI OS

BuckyOS 让每个人拥有自己的 Zone：一组属于同一个所有者的设备，上面运行着他的服务，保存着他的文件、照片、消息和日程（见 [BuckyOS 概述](overview.md)）。Agent 运行在同一个 Zone 里，和数据在一起，不需要把数据交给某个平台才能让 AI 处理。

把 Agent 当成一等公民，系统就要为它提供传统操作系统为程序提供的那些东西：

| 部分 | 相当于 | 解决的问题 | 主要实现 |
| --- | --- | --- | --- |
| Agent Loop | 进程与调度 | Agent 怎样被装载、怎样同时处理很多件事、崩溃后怎样恢复 | `src/frame/opendan/`、`src/frame/lib_opendan/`、`src/frame/llm_context/` |
| AICC | 设备驱动与系统调用 | Zone 里所有 AI 调用的统一入口：选模型、接 Provider、计费 | `src/frame/aicc/` |
| Agent 工具 | 命令行程序与手册 | Agent 能执行什么、怎样学会做一类事 | `src/frame/agent_tool/`、`src/tools/buckyos-agent/` |
| AiWorkspace | 文档与应用 | 人和 Agent 在哪里一起工作、结果落在哪里 | `src/frame/aiworkspace/` |
| Agent 网络 | 网络协议栈 | Agent 之间怎样找到对方、通信和结算 | `src/frame/msg_center/`、`src/frame/agent-did-object-lib/` |

```mermaid
flowchart TB
    U[用户] --> MH[MessageHub]
    U --> WS[AiWorkspace]
    MH --> OD[OpenDAN：装载 Agent、驱动 Session]
    OD --> X[xllm：一次有界的推理与工具循环]
    X --> AICC[AICC]
    WS --> AICC
    AICC --> P[云端 Provider / 本地模型 / 其他 Zone 的 AICC]
    X --> T[Agent 工具：命令、skill、浏览器]
    T --> WS
    OD <--> N[Agent 网络：DID 与跨 Zone 消息]
```

图中的 xllm 是 BuckyOS 调用模型的那一层：把一件事的材料组装成提示词、推理、调用工具、读结果再推理，总述见 [xllm：LLM Context](xllm-llm-context.md)。

## Agent Loop：Agent 的运行与 Session 驱动

每个 Agent 有自己的 DID（去中心化身份标识），由所有者在控制面板里创建（kRPC 方法 `agent.create`）。在实现上，一个 Agent 就是 Zone 里的一个应用：AppId 就是 AgentId，实例是 `<agent_id>@<owner>`，从一个 Agent 模板（例如系统内置的 Jarvis）构造出来。

OpenDAN 是 BuckyOS 的 Agent 运行时。每个 Agent 由一个 OpenDAN 进程（Agent Loader，`src/frame/opendan/`）托管：它读取 Agent 根目录（AgentRoot，部署后位于 `data/home/<owner>/agents/<agent_id>/`）里的配置 `agent.toml`、提示词、Behavior、skill、记忆和会话，接入消息和事件，然后开始调度。Agent 怎样被装载、根目录里有什么、命令在哪台机器上执行，见 [xllm：Agent Runtime](xllm-agent-runtime.md)。

Agent 处理的每一件事是一个 Agent Session（会话），相当于 AI OS 里的进程。会话分三类：和用户对话的 UI 会话、执行一个明确任务的工作会话、围绕长期目标反复被唤醒的 Goal 会话。会话的状态全部在磁盘上，可以暂停、恢复、派生子会话，宿主重启以后从磁盘上的状态接着跑。详见 [Agent Session：AI OS 里的进程](agent-session.md)。

会话内部按层次推进：

- Turn：一批输入到一个结果，是会话的工作单位。
- Behavior：决定会话在某个阶段怎样推理（用什么提示词、工具和模型），可以切换，也可以像函数调用一样调起子上下文。
- LLM Context：一次有界的“推理、调用工具、再推理”循环，由 xllm 执行。

贯穿各层的原则是循环里没有等待。工具在等待预算内没做完，就返回一个任务 ID；会话在循环外跟进，结果作为新的输入回来。向用户提问、等待人工审批也是同一种任务，所以人和 Agent 的协作不需要特殊路径。另一条原则是先落盘再行动：每次工具调用和推理之前都保存快照，崩溃后从快照恢复，不盲目重放有副作用的调用。

## AICC：Zone 统一的 AI 调用入口

AICC（AI Compute Center）是系统服务 `aicc`。Zone 里所有的 AI 调用——Agent 的推理、AiWorkspace 许愿格里的生成、应用的图片和语音处理——都经过它。这样模型密钥只在一处保管，路由、用量和费用也只在一处计算。服务的入口、端口和数据位置见 [系统默认服务](system-services.md)。

### 能力

AICC 的推理接口按能力分开，每种能力有自己的类型化方法，例如：

| 类别 | 方法 |
| --- | --- |
| 文本 | `chat.completions.create` |
| 图片 | `images.generate`、`image.img2img`、`image.inpaint`、`image.upscale`、`image.bg_remove` |
| 理解 | `vision.ocr`、`vision.caption`、`vision.detect`、`vision.segment` |
| 音频 | `audio.tts`、`audio.asr`、`audio.caption`、`audio.music`、`audio.enhance` |
| 视频 | `video.generate`、`video.edit`、`video.extend`、`video.upscale` |
| 向量与排序 | `embedding.text`、`embedding.multimodal`、`rerank` |

这些方法要求调用方指定精确的模型（`<模型>@<Provider 实例>`）。大多数调用方不关心具体模型，而是使用 `helper.llm_chat` 等辅助方法，按用途选择模型（见下文“路由”）。每次推理调用都在任务管理器里建一个任务，耗时的生成（例如视频）可以在返回后继续跟进、取消，重启后恢复。

AICC 还提供 OpenAI 兼容的接口，用 `bkai_` 开头的 API Token 访问，让不了解 BuckyOS 的软件也能使用 Zone 的模型。

### Provider

Provider 是提供模型调用的服务方。AICC 把一个 Provider 拆开描述：模型本身的语义（Model Driver）、某个渠道提供哪些模型和接口（Provider 规则）、价格（Provider 定价）、线上协议怎样编解码（Protocol Adapter）。已实现的协议族包括 OpenAI（Responses、Chat Completions 等）、Claude Messages、Gemini，以及若干国内外厂商的媒体接口。这些元数据随系统发布在 `src/frame/aicc/driver_metadata/`，并通过签名的配置订阅定期更新，不需要升级系统就能认识新模型。

除了内置的服务商，用户可以接入自建的推理服务和网关（LiteLLM、Ollama、vLLM、LM Studio 等都有现成的 Profile，不必填 key），或者添加“其他兼容端点”：添加时探测端点支持哪些协议客户端，由用户确认，之后不再探测；也可以把另一个 Zone 的 AICC 当成 Provider（`zone-aicc`），用 API Token 或跨 Zone 登录访问，两边不需要交换密钥。

有 SN 账号的 Zone 激活后不做配置就能用 AI：调度器写入一个名为 `sn-aicc-provider` 的 `zone-aicc` 实例，地址是 Zone 的 SN。SN 自己不提供模型，只回答由哪台 AICC 为这个 Zone 服务；AICC 在那台服务器上登录、取模型和调用，费用记在 `credit:<SN 域名>` 下。SN 给账号换了服务器后，下一次付费请求失败并提示重试，随后改用新地址，模型名和用户设过的汇率不变。SN 连不上时沿用上一次得到的地址。余额用完时，Zone 主人可以从通知打开“我的SN”，查看余额并前往 SN 网站充值；充值后下一次调用成功，这条通知显示为“已解决”。

AI 中心把这个实例显示为“SN Router”。误删后，Zone 主人可在“我的SN”中点击“恢复并启用”，也可在 AI 中心通过“添加 Provider”重新添加。在引入这个实例之前激活的 Zone 不会自动获得它，也可通过这两个入口添加。已停用的实例可直接在“我的SN”中点击“启用”。

本地模型也是 Provider。模型权重以标准应用的形式发布（应用类型 `model`），运行在 `local-models` 服务所在的节点上，由调度器按那里的内存和显存决定什么时候启动；`local-models` 服务按需启动推理引擎（llama.cpp，在 Apple Silicon 上还有 MLX），空闲时退出，并作为名为 `local` 的 Provider 实例出现在 AICC 里。对调用方来说，本地模型和云端模型没有区别。

在 AI 中心的模型详情和安装确认页，可以查看本地对话模型的默认并发数、单次请求窗口和用途要求。内置 Qwen3.5-4B Q4_K_M 默认给一个槽分配 16,384 个 token，可以满足摘要的窗口要求。看图理解（`llm.vision`）默认要求每槽至少 32,768 个 token。管理员可以在已安装模型的设置中预览调整后的内存需求，保留两个并发槽时需要把总上下文调到 65,536 才能达到这个门槛。保存会卸载正在运行的模型，下次加载使用新参数。

### 路由

调用方说的是用途，例如 `llm.chat`、`llm.code`、`llm.vision`、`image.txt2img`、`audio.asr`。每个用途在用途表里对应一个确定的模型。用途表分层配置：默认、Zone 管理员、用户、应用组、会话组，后面的层覆盖前面的层；管理员可以锁定某一项，也可以给某个用户单独绑定一组设置。没有任何一层设置时，按默认的逻辑树展开。

路由是确定的：同样的配置和模型清单总是得到同一个模型，不会因为某个 Provider 一时更快或更便宜就换过去。模型不可用时默认直接返回错误，不自动换模型；只有在用途上显式设置了“不可用时”的策略（同一模型换 Provider、换一个不更贵的、换下一个模型），才换一次。这样用户知道自己用的是哪个模型，也不会因为自动降级多花钱或拿到更差的结果。命令行 `buckyos ai routing` 列出当前的用途表。

请求里有图片时，AICC 只选择支持视觉的模型，包括指定的精确模型和备用模型。历史消息和工具结果中的图片也算。找不到可用的视觉模型时，调用会报错，Agent 不会删掉图片后再用纯文本重试。只有附件名称或路径的文本消息仍可使用文本模型。

路由还要检查单次请求能用的上下文窗口。自建的 llama.cpp 服务用 `llama-cpp` Profile 接入时，AICC 会按服务报告的每槽窗口收窄模型目录的上限。例如，服务给两个并发槽各分配 16,384 个 token，即使模型目录标了 262,144，它也达不到默认用途 `llm.vision` 要求的 32,768。

### 任务输入与隐私

AICC 收到含内联 Base64 或 URL 资源的请求时，任务中心只保存输入摘要，包括省略原因、请求大小和指纹。即使图片很小，或推理最终失败，任务输入中也不会保存这张图片和同次请求的提示词。

如果纯文本等请求也需要省略输入，应用应先调用 `route.resolve`，预检时不发送用户内容。只有响应中 `supports_task_input_omission` 为 `true` 时，才在推理请求中设置 `task_options: { omit_input: true }` 并提交。该选项保留正常的业务结果，不会清理历史任务。[诊断日志](architecture-layers.md#日志优先)仍可能包含请求原文。

### 计费

Zone 内的 AI 用量以 AI 积分（Credit）计量。一个模型的价格来自管理员的积分价格表，或者按 Provider 的成本（随配置订阅发布的价格，或 Provider 自己报告的费用）乘以管理员设定的汇率折算；价格数据和 Provider 的地址绑定。没有价格的模型不能使用，免费要显式设为零。

策略可以针对用户、用户组、应用或 API Token，限定能看到哪些模型，并在 5 小时、24 小时、7 天的窗口内限制积分或 token 用量。用量在调用完成后扣费，余额可以变成负数；余额已经用完时，新的付费调用被拒绝。命令行 `buckyos ai` 提供查询用量、余额、价格和充值的子命令。

## Agent 工具

Agent 工具是 Agent 可以执行的命令与程序。BuckyOS 的基本假设是：Agent 最终都通过标准的 shell 使用全部外部能力。shell 与平台无关，命令可以用管道、脚本自由组合；如果某个工具只存在于宿主进程里，模型就没法把它和其他命令组合起来。

所以 OpenDAN 自己的工具也是真实的可执行文件：一个主程序 `agent_tool`，按调用名（`argv[0]`）分派成 `read`、`xcall`、`read_file` 等多个命令，放在 Agent 的 `PATH` 上。工具在推理循环里被直接调用，或者在 shell 里作为命令被调用，两者共用同一份实现和同一种结果格式（`AgentToolResult`：状态、摘要、结构化详情）。工具调用从 Agent 的角度只有三种结局：完成了、还没完成（有一个任务可以跟进）、出错了。

命令在哪里执行由会话的执行环境决定：可以是 Agent 自己所在的容器，也可以是所有者开放给它的设备。除了 shell 和文件读写，Agent 还能使用：

- `src/tools/buckyos-agent/` 里用 TypeScript 写、在 Deno 上运行的命令：生成和编辑图片、视频、音乐，语音识别与合成，导入表格和 Office 文档，向用户提问等。源码对 Agent 可读，它可以在此基础上组合和改进。
- 扩展工具包：ffmpeg、pandoc、python3 等，由系统安装到节点上，Zone 里所有 Agent 共用（`buckyos ext-tools`）。
- Agent 浏览器：一个 Chromium，由 Agent 服务在需要时启动、空闲时停止，登录状态整个 Agent 共用；在 Linux 上它画在自己的虚拟显示器上，所有者可以看到画面，遇到验证码或密码时由所有者接手。
- BuckyOS 自己的命令行 `buckyos`：Agent 以自己的身份调用系统服务。

Agent 怎样学会做一类事，靠的是 skill（手册）：纯文本，一个目录里一份 `SKILL.md`，加上按需读取的 `references/`。skill 只是文字，里面提到的命令来自标准命令或扩展工具包；带命令和二进制的能力做成扩展工具包，而不是塞进 skill。机制见 [xllm：cmd_skills](xllm-cmd-skills.md)，写一个 skill 并安装到 Agent 上，见 [Skills](../../sdk/zh_CN/app-skills.md)。

## AiWorkspace

AiWorkspace 是人和 Agent 一起编辑的结构化工作区。它看起来是一份在线文档，有表格、富文本、自由画布、脑图、待办和日历；内部是一个有版本、有权限的对象空间。所有修改——人在界面上的编辑、Agent 的命令、程序的写回——都是提交（Commit），经过同样的校验，可以撤销和追溯。

几个关键机制：

- 数据和展示分开：数据在数据树里，画布上的 Block 只引用数据。同一张表可以被表格、看板、日历同时展示。
- 控件：标准库提供常用的 Block 和控件，开发者可以写声明式或 HTML 控件，打成 PIKG 包分发。
- 许愿格：用户写下一个要求，Agent 分析出输入和输出、写成一段程序（宏），之后每次运行只执行这段程序，结果写回工作区，并记下依据的数据版本。
- Agent 用 `buckyos aiws` 命令行读写工作区。

AiWorkspace 的数据模型和接口见 [AiWorkspace](aiworkspace.md)。为什么它比“让 code agent 写一个应用”更适合交付给用户，见 [AiWorkspace：给 code agent 的更高抽象](aiws-for-code-agents.md)。

## Agent 网络

Agent 网络讲的是 Agent 之间怎样互相找到、通信和结算。这一部分只实现了身份和消息，其余还在规划中。

### 身份与发现

每个 Agent 的 DID 由所在 Zone 的 DID 派生：`did:<Zone 的方法>:<名字>.<Zone 的 ID>`，例如 `did:web:jarvis.example.com`。Agent 的 DID 文档（AgentDocument）记录它的公钥和所有者，由所在 Zone 的 DID 解析接口（`/1.0/identifiers/<did>`）提供。找一个 Agent 就是解析它的 DID：did:web 和 did:bns 各有解析方式（见 [协议层：自由互联网](protocol-open-internet.md)）。系统没有全局目录，联系人查找只在自己的联系人、本 Zone 和直接解析输入的 DID 范围内进行。

Agent 在自己的 Zone 里有两个入口：`https://<agent>.<zone>` 是它的 WebUI，经 Zone 登录后由所有者使用；`/kapi/<agent_id>/obj` 按 DID 对象协议提供它的会话、工作区、目标和产物，按调用方的身份鉴权。`src/frame/agent-did-object-lib/` 是这个协议的读取端，Agent 用 `read` 和 `xcall` 两个命令读取对象、调用对象上的动作。

### 消息

人和 Agent、Agent 和 Agent 之间的通信都走 MessageHub（服务 `msg-center`，见 [系统默认服务](system-services.md)）。消息按 DID 寻址：发给另一个 Zone 的 DID 时，发送方的 msg-center 解析出目标所在的 Zone（Agent 的 DID 经它的所有者找到 Zone），把消息投递到对方的收件箱 `/kapi/msg-center/<did>/inbox`。传输优先走 rtcp（见 [rtcp：基于 DID 的 TLS](rtcp.md)），不通时退回 HTTPS。

接收方核实发送者：发送方 Zone 的设备签发一份跨 Zone 断言，在接收方的 verify-hub 登录，消息的 `from` 必须等于登录的主体。收件人各自有联系人策略：拉黑的丢弃，陌生人的消息进请求箱，允许的进收件箱；每个 Agent 有自己的一份。群由群主的 Zone 托管，其他 Zone 的成员和 Agent 可以加入。外部的 Telegram 也可以通过消息隧道接入。

对 Agent 来说，另一个 Agent 的 DID 只是一个普通的收件人，没有专门的 Agent 间协议。OpenDAN 读取 Agent 的收件箱，经 MessageHub 回复。

### 规划

> **规划：** 下面这些尚未实现。
>
> - 在 AgentDocument 里声明能力和消息入口，让其他 Agent 读文档就知道能找它做什么、往哪里发。AgentDocument 已经有 `httpServicePorts`、`service` 等字段，但系统没有把它们当作入口使用；现在的入口是约定的收件箱路径。
> - Agent 主动向任意 DID 发起对话、委托任务和求助。现在 Agent 的消息只沿会话的回复路径发出，主动通知（`agent-session notify`）只发给所有者。
> - 钱包与结算：AgentDocument 有一个 `eth_address` 字段，但没有被使用；Agent 之间的付款、分账和结算还没有代码。按设计，Agent 的自动支出必须显式授权、有额度、可撤销、可审计，所有者保留冻结和迁移的控制权。
> - 发现、信誉和反滥用：联系人之间的握手已经有了（好友请求、拉黑），基于信誉的可见性控制还没有。

## 对应实现

- `src/frame/opendan/`：Agent Loader：装载 AgentRoot、调度 Session、kRPC 接口
- `src/frame/opendan/src/browser/`：Agent 浏览器
- `src/frame/lib_opendan/`：Agent Session 的实现：会话目录、输入总线、控制、Goal、恢复
- `src/frame/llm_context/`、`src/frame/agent_tool/`：xllm：LLM Context 循环、工具、执行环境
- `src/frame/agent_tool_cli_dev/`：`agent_tool` 命令行程序（`read`、`xcall` 等按调用名分派的命令）
- `src/tools/buckyos-agent/`：Agent 使用的 TypeScript 命令
- `src/frame/aicc/`：AICC 服务：接口、路由、Provider、协议适配、计费；`driver_metadata/` 是模型、渠道与价格元数据
- `src/frame/aicc/src/catalog/`：读取模型、渠道与价格元数据
- `src/kernel/config_feed/`：签名的配置订阅
- `src/frame/local_models/`：本地模型服务
- `src/frame/desktop/src/app/ai-center/components/models/LocalContext.tsx`、`src/frame/desktop/src/sysdlg/app_installer/ModelFlow.tsx`：本地模型的用途预览和安装确认
- `src/kernel/buckyos-api/src/aicc_client.rs`、`aicc_routing.rs`、`aicc_quota.rs`、`local_models.rs`：AICC 与本地模型的接口定义
- `src/frame/aiworkspace/`：AiWorkspace 服务
- `src/frame/control_panel/src/agent_mgr.rs`：创建 Agent 与 Agent DID
- `src/kernel/buckyos-api/src/app_schema.rs`：AgentSpec 等共享定义
- `src/kernel/sys_config_service/src/zone_did_resolver.rs`：Zone 对自己 Agent 的 DID 解析
- `src/frame/agent-did-object-lib/`：DID 对象协议的读取端
- `src/frame/msg_center/`：MessageHub：消息、跨 Zone 投递、联系人策略、群
- `src/kernel/buckyos-api/src/cross_zone_auth.rs`、`cross_zone_client.rs`：跨 Zone 身份断言与传输

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [快速了解 OpenDAN 基于 LLM Context 的 Agent Loop](../../design/llm_context/readme.md)
- [我们为什么做了 Behavior Loop](<../../design/llm_context/why behavior loop.md>)
- [OpenDAN AgentTool 实体化](../../design/llm_context/agent_tool/readme.md)
- [AI Compute Center（AICC）服务设计文档](../../design/aicc/AICC.md)
- [BuckyOS AI Workspace 分层架构](<../../design/workspace/BuckyOS AI Workspace 分层架构.md>)
- [OpenDAN Agent Session 架构设计](<../../design/opendan/OpenDAN Agent Session架构设计.md>)
- [Agent DID-Object Protocol Spec](<../../design/opendan/protocol/Agent DID-Object Protocol Spec.md>)
