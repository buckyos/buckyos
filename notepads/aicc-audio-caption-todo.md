# AICC `audio.caption` 音乐描述 TODO

2026-11-30 · 已实施，未提交（实施记录见文末）

为素材库和剪辑时间轴增加 `audio.caption`。输入一首音乐或其中一段，默认返回简短的自然语言描述。剪辑器可以同时请求带起止时间的分段描述，用于找到“鼓点开始加密”“铜管进入，气势展开”等变化。首个参考后端为 FUTGA-7B。

## 公开契约

沿用 `vision.caption` 的候选描述语义和 AICC typed method 信封。方法名和 `api_type` 均为 `audio.caption`，能力归入 `audio`。调用者可以直接指定 `exact_model`，也可以先通过 `route.resolve` 获取它。[Rust 类型定义](../src/kernel/buckyos-api/src/aicc_client.rs) · [AICC 调用约定](../doc/aicc/frozen_user_api.md)

| 请求字段 | 约定 |
| --- | --- |
| `audio: ResourceRef` | 必填。使用与 `audio.asr` 相同的音频资源引用。 |
| `time_range?: TimeRange` | 省略时分析整份输入。指定时只分析源音频上的半开区间 `[start_seconds, end_seconds)`，两端为有限秒数，且满足 `0 ≤ start < end ≤ 源时长`。 |
| `style?: "short" \| "dense"` | 默认 `short`，用一两句写最显著的听感。`dense` 可以展开配器、音色、节奏、力度和段内变化。两种风格均可请求分段。 |
| `language?: string` | BCP 47 输出语言标签，如 `zh-CN`。它适用于总述和所有段落，也适用于纯器乐。省略时使用后端默认输出语言。 |
| `n?: u32` | 正整数，默认 1。指定同一范围的候选描述数；每个候选各自携带总述和所请求的段落。 |
| `return_segments?: bool` | 默认 `false`，成功响应省略 `segments`。`true` 时，每个候选均返回至少一段。 |

实现采用固定的描述任务，调用方无需编写 prompt。提示模板的语义为“描述最显著的听感，并指出造成这种听感的声音。优先写能听出的乐器与音色、节奏与力度以及前后变化。请求分段时，按明显的音乐变化划分，各段给出可独立阅读的一句描述。” 固定的是任务与格式，测试允许措辞变化；逐拍时间、精确 BPM 和剪辑建议不属于返回字段。

## 请求与成功结果示例

以下为 typed method 的参数和结果，模型实例名及内容仅作示意。

```json
{
  "exact_model": "futga-7b@local",
  "audio": {"kind": "url", "url": "https://example.com/track.wav"},
  "time_range": {"start_seconds": 30, "end_seconds": 50},
  "style": "short",
  "language": "zh-CN",
  "return_segments": true
}
```

```json
{
  "task_id": "task-001",
  "status": "succeeded",
  "captions": [
    {
      "text": "低音弦乐反复铺底，鼓点逐渐加密，随后铜管和重鼓齐入，气氛从紧张转为恢宏。",
      "segments": [
        {"start_seconds": 30, "end_seconds": 42, "text": "低音弦乐反复，鼓点由疏到密。"},
        {"start_seconds": 42, "end_seconds": 50, "text": "铜管和重鼓齐入，声音更厚，气势展开。"}
      ]
    }
  ]
}
```

`captions[i].text` 总是描述整个请求范围。段界以输入资源开头为零点，按时间排序，连续覆盖请求范围，每段长度为正。模型明确判断全段听感稳定时可返回一段。段界表示音乐变化的大致位置，剪辑器可用它选段，再对齐实际鼓点。纯文本消费端读取 `captions[0].text`。

## 实施任务

- [x] **接通公开调用路径。** 在 Rust API 加入 `AudioCaptionRequest`、`AudioCaptionResponse`，用音频专用候选类型承载 `segments`，复用 `ResourceRef`、`TimeRange` 和公共请求/响应字段。对照 `vision.caption` 接通方法常量、类型化客户端、kRPC 分派、服务处理、结果校验及文本摘要。同步 Web SDK 对应方法和类型，更新 AICC 方法表与请求、响应示例。[Rust API](../src/kernel/buckyos-api/src/aicc_client.rs) · [服务入口](../src/frame/aicc/src/service/management.rs) · [结果校验](../src/frame/aicc/src/protocol/result.rs) · [Web SDK](../../buckyos-websdk/src/aicc_client.ts) · [API 设计](../doc/aicc/aicc_api设计.md)
- [x] **注册可执行的模型能力。** 为实际接入的 FUTGA 后端配置 operation binding、模型元数据和逻辑用途，使 `route.resolve → audio.caption` 与直接调用 exact model 都能到达它。后端按已实现的语言、候选数、分段和时长能力处理请求，无法满足显式要求时通过现有 AICC 错误返回原因。[绑定约定](../doc/aicc/provider_operation_bindings.md) · [驱动元数据](../src/frame/aicc/driver_metadata/)
- [x] **接入 FUTGA 推理。** 解析音频资源和时长，将选取范围及固定提示词映射到 `generate(wav_path, prompt, bdr=..., num_return_sequences=...)`。上游 `bdr` 按秒裁切，默认 `(0, 240)`；显式传入本次实际处理范围。长输入超过后端经验证能覆盖的时长时，分窗汇总或报告具体限制。官方模型卡标注英语；提供 `zh-CN` 时验证后端能生成中文，或在适配层翻译总述和分段文本并保留同一组时间值。[推理源码](https://huggingface.co/JoshuaW1997/FUTGA/blob/main/model.py) · [提示词示例](https://huggingface.co/JoshuaW1997/FUTGA/blob/main/cli_inference.py) · [模型卡](https://huggingface.co/JoshuaW1997/FUTGA)
- [x] **将原始输出转换为契约。** `generate` 返回候选字符串列表；从每条文字分别提取总述和段落。为适配器选定明确的边界单位，解析后校验顺序、范围、覆盖及非空描述。论文示例使用相对于所分析片段的百分比，换算为 `start_seconds + 百分比 / 100 × (end_seconds − start_seconds)`。对已裁切或分窗的输入只叠加一次源偏移。请求分段却只得到总述、边界单位无法判定或越界时，返回可诊断的失败；从总述补造一段会让剪辑器误以为模型判断整段稳定。[论文表 1](https://aclanthology.org/2024.nlp4musa-1.17.pdf#page=3)

## 验收

- [x] **默认路径与选路。** 只传 `exact_model` 和 `audio`，通过实际 AICC 调用入口取得一个非空总述，省略 `segments`；素材库能读取第一条文本。只有 ASR 模型可用时，验证 `audio.caption` 路由报告无匹配模型。补齐请求和响应样例，并确认原有 `vision.caption` 契约用例仍通过。[现有协议测试样例](../src/frame/aicc/src/protocol/testdata/aicc_contract/v1/)
- [x] **源时间轴。** 以确定性的适配器样例分析 `[30, 50)`，原始边界 `0%、60%、100%` 应得到 `[30, 42)`、`[42, 50)`。单段音乐覆盖整个请求范围。`n=2` 得到两个候选，各候选内部的段数独立于 `n`。
- [x] **失败可区分。** 负时间、空区间、超过源时长及 `n=0` 按请求错误处理。另测模型只给总述、段界倒序和单位不明，确认请求分段时报告推理结果错误。用超过 240 秒的输入验证能处理尾部，或收到明确的时长限制。
- [ ] **真实音乐。**（机器侧已过，见文末 DV；音色、节奏、变化还要人试听） 在接入的 FUTGA 实例上，分别跑一次全曲总述和一次指定范围的中文分段。保留可复现的样本标识、请求、模型版本和响应。试听核对主要音色、节奏和至少一处明显变化，记录段界误差。契约测试使用固定样例；模型效果以真实试听和返回结果验收。

## 实施记录（2026-11-30）

owner 追加的约束：**本地实现用 FUTGA-7B，测试时可以用，但不要把 FUTGA 加入系统。** 所以仓库里没有 FUTGA 的 Model Driver、Provider 规则、Known Provider，也没有后端代码；“注册可执行的模型能力”和“接入 FUTGA 推理”两项由仓库外的测试后端加 Zone 本机目录覆盖完成（见下）。上面勾选的实施任务按这个口径理解。

### 落点

- **公开协议**（`src/kernel/buckyos-api/src/aicc_client.rs`）：`ai_methods::AUDIO_CAPTION`、`ApiType::AudioCaption`（能力 `audio`）、`AudioCaptionStyle`（`short` / `dense`）、`AudioCaptionSegment`、`AudioCaption`（`text` + 可选 `segments`）、`AudioCaptionRequest`（复用 `ResourceRef`、`TimeRange`）、`AudioCaptionResponse`；解析阶段校验：区间有限、`start ≥ 0`、`start < end`、`n ≥ 1`、`language` 是 ISO 639 主标签的 BCP 47 形状、未知字段拒绝。`AiccCall`、类型化客户端、`AiccHandler` 默认实现、kRPC 分派齐全。
- **服务**：`service/management.rs` 的 typed handler；`service/inference.rs` 在资源物化后调用 `settle_time_range`：读出源时长，把省略的 `time_range` 补成整份音频，超出源时长（0.1 s 以内视为到结尾）、起点在结尾之后、读不出时长的格式（WAV、MP3 以外）带区间都按 `invalid_request` 拒绝。之后所有协议客户端看到的都是显式区间。
- **协议客户端**：不新增客户端。`audio.caption` 挂在 `openai-chat-completions`（官方口径，对自定义开放）的 `chat.completions.create` 上，普通优先级（Chat Completions 里只有这一个 `audio.caption` 绑定），codec 在 `protocol/audio_caption.rs`：
  - 区间不是整份音频时，AICC 自己切片：WAV 按采样（PCM / float / A-law / µ-law），MP3 按帧（起点最多早一帧，丢掉 Xing/Info/VBRI 头帧），`media/mod.rs` 的 `clip_audio`。模型只听到这一段，时间轴由 AICC 掌握。
  - 音频放 `input_audio` 块，固定任务放文本块；`style`、`language`、分段要求写成提示词里的 `Length:`、`Language:`、`Segments:` 行。分段时带 `response_format`（json_schema `audio_caption`：`{"text", "segments": [{"start_seconds", "end_seconds", "text"}]}`，秒数相对所发音频开头）；`n > 1` 时带 `n`，每个 choice 一个候选。
  - 解码：候选数不足、只给总述、倒序、负长度、越界、缺口/重叠、单位像百分比都报 `provider_error`，不补造段；两端和相邻段界在容差（所发音频时长的 2%，0.5–2 s）内对齐；只叠加一次源偏移，秒数保留到毫秒。
  - `protocol/result.rs` 对任何客户端（包括 `aicc-krpc`）的结果再查一遍：非空候选、非空描述、要么都没有段要么每个候选都有、段长为正、首尾相接。
- **`aicc-krpc`**：`audio.caption` 加进可转发的 API 类型。按 `aicc-zone-aicc-provider-todo.md` §4.8，0.7.0 发布前的新增都算合同版本 1（个人音色同样如此）；若 0.7.0 已经算发布，需要改成 `method_since("audio.caption") = 2` 并升合同版本。
- **逻辑树**：`default.logical-tree.json` 加用途 `audio.caption`（hybrid、latency_first、tier audio），`feed.lock.json` 已重算。
- **Web SDK**（`buckyos-websdk/src/aicc_client.ts`）：`AICC_AI_METHODS.AUDIO_CAPTION`、类型、`audioCaption()`（发送前做同样的形状校验）、Jest 用例。owner 已提交为 websdk `ae0e74d`（`fix/aiws-test-unused-method` 分支）。
- **其他**：workflow 适配器加了 `audio.caption`；修了 Chat Completions 错误解码把 `"code": null` 当成代码 `"null"` 的既有问题（错误信息原来是 `OpenAI null: ...`，现在用 `type` 标注；这一处修复未部署）。
- **文档**：`aicc_api设计.md` 方法表与 §10.6、`frozen_user_api.md` 方法表、`protocol_clients.md`（生成表）。
- **测试**：buckyos-api 1 个；aicc 新增 codec 8 个、媒体切片 2 个、选路 1 个（只有 ASR 模型时无候选），合同样例 `testdata/aicc_contract/v1/{requests,responses}/audio.caption.json`；`cargo test -p aicc --lib` 985 全过，`buckyos-api` 450 全过，workflow 的 aicc 用例全过，websdk Jest 全过。
- **DV 脚本**：`test/aicc_test/audio_caption_dv.ts`（模型、样本都从环境变量来，不写死 FUTGA）。

### 仓库外（不进系统）

- 测试后端：`/home/lzc/projects/local_models/futga_server/`（Chat Completions 子集：一个 `input_audio`、按 `Length:`/`Language:` 行和 `response_format` 决定风格、语言和分段；README 有设置对比和 30 s 窗口的证据）。venv `local_models/futga-venv`，权重 `local_models/futga/converted`（所有 pickle 都以 `weights_only=True` 读出再存成 safetensors；BEATs 的 Azure 链接返回的是错误页，换成 microsoft/unilm 的 OneDrive 官方链接，sha256 与三个镜像一致）。
- DV 用 metadata：`local_models/futga-aicc-metadata/`（Model Driver `futga/futga-7b`，`api_types: ["audio.caption"]`，挂 `audio.caption`；Known Provider / 规则 `futga-local`，客户端 `openai-chat-completions`，`audio.caption → chat.completions.create`），拷到 Zone 的 `/opt/buckyos/etc/aicc/driver_metadata/local/`（本机目录覆盖，信用 900）。
- 后端事实：FUTGA 只看前 30 s（Whisper 固定 3000 帧，BEATs 特征被截到同长），所以后端对超过 30 s 的音频回 400 并写明上限，不分窗。原始输出不是论文里的 `From X to Y`，而是 markdown 标题 `**0-30% - Intro:**` 加要点，单位仍是片段百分比，由后端换成秒。原 CLI 的 `repetition_penalty=1.5` 在采样时会破坏格式，改用 1.0。中文由本地 `opus-mt-en-zh` 翻译总述和各段，时间值不变。

### DV（2026-11-30，本机 Zone test.buckyos.io）

部署：只替换 AICC 二进制（`uv run buckyos-build.py -s aicc`，拷到 `/opt/buckyos/bin/aicc/aicc`，owner 在终端 `sudo kill` 让 node-daemon 重启 AICC），本机目录覆盖放 FUTGA metadata。样本与来源见 `local_models/futga_samples/SOURCES.md`（Wikimedia Commons，公有领域 / CC BY 3.0），每次请求与响应（去掉音频）在 `futga_samples/aicc_dv/`。样本以 Zone 对象（NDM 上传，`named_object`）传入：内联资源上限是 4 MiB。

后端：FUTGA-7B（HF `JoshuaW1997/FUTGA` rev `af12153e`，底座 vicuna-7b-v1.5 rev `3321f76e`、whisper-large-v2 rev `ae464276`、BEATs iter3+ AS2M cpt2），CPU float32，i7-13700KF（与几台 VM 共用），常驻约 30 GB。实例 `futga-local-dv`（`local_inference`，超时 900 s）。

| 检查 | 结果 |
| --- | --- |
| 加 FUTGA 之前：Zone 里只有 ASR（`audio.asr` → `gemini-3.5-transcribe@gemini-default`）时，`route.resolve(audio.caption)` | `no_candidate_model`：“no connected model serves audio.caption” |
| 加实例 | 库存 1 个模型（`futga-7b`，未定价） |
| `route.resolve(audio.caption)` | `futga-7b@futga-local-dv` |
| 只传 `exact_model` + `audio`（`funk_105-130.wav`，25 s） | 一个非空总述、无 `segments`，32 s |
| 负时间、空区间、`n=0`、超过源时长 | 都是 `invalid_request`，信息写明原因（“past the end of the 25 s audio”） |
| `Convergence`（366.57 s MP3）`[270, 295)`，`zh-CN`，分段 | 3 段 `[270, 278.51)`、`[278.51, 286.77)`、`[286.77, 295)`，中文，159 s |
| 同区间 `n=2`、`dense`、分段 | 两个候选各 3 段，段界各自不同（277.51 / 278.51），290 s |
| 尾部 `[340, 366)` | 3 段覆盖到 366，128 s |
| 整首 366 s 不带区间 | 明确的上限：“audio is 367.0 s long; this FUTGA backend covers at most 30 s per request: send a time_range of at most 30 s” |
| FLAC 带区间 | `invalid_request`：“time_range needs WAV or MP3 audio … this audio is audio/flac” |

段界误差（没有人耳试听，用每秒响度曲线对照）：`Convergence [270, 295)` 在约 276 s 突然降 10 dB、约 290 s 重新变响；FUTGA 的段界 278.51 / 277.51 和 286.77，误差约 1.5–2.5 s 和 3.2 s。后端子 agent 在三段 25 s 片段上的观察相同：段界多落在 30% / 65% 附近，像模型习惯多于听出的变化（Grieg 约 1 s，其余 3–5 s），还会编出不存在的乐器（管弦乐里出现人声、马林巴）。中文翻译能看懂大意，但乐器术语常错（brass → 黄铜，verse → 诗歌）。**主要音色、节奏和变化还需要人试听核对**，样本是 `futga_samples/funk_105-130.wav` 和 `originals/convergence_airmen_of_note.mp3` 的 270–295 s。

### 替 owner 定的取舍

1. 协议用 Chat Completions + `input_audio`，不为 FUTGA 或“音频描述后端”发明协议客户端：这是 vLLM、OpenAI、OpenRouter、百炼兼容模式等音频 LLM 的通用写法，Gemini 等云端模型以后只需 metadata 就能接上。FUTGA 那种专用格式（百分比、markdown）由它自己的服务层转换。
2. 时间轴由 AICC 管：AICC 切片、告诉模型片段长度、要求相对秒数、只叠加一次偏移。代价是只有 WAV、MP3 能指定区间（其他格式只能整段描述）。
3. 风格、语言、分段这些要求写在提示词的固定行里；无法满足时（语言、时长、候选数）由后端报错，AICC 原样带回原因，没有在 Model Driver 里另加能力声明（机制越少越好）。
4. 容差：相邻段界、两端在所发音频时长的 2%（0.5–2 s）内对齐，超出即报错，不修补。
5. 默认 `style` 是 `short`；`language` 只接受 ISO 639 主标签（`Chinese` 这样的语言名拒绝）。

### 没做 / 待 owner

- **没有系统内置的 `audio.caption` 模型**：按 owner 要求不加 FUTGA。Gemini、gpt-4o-audio、Qwen-Omni 这类音频 LLM 要用的话，在 Model Driver 写 `audio.caption` 并在规则里绑定 `chat.completions.create` 即可；Gemini 走 `gemini-interactions` 时还要给那个客户端加实现。
- **Desktop AI Center**：用途列表是写死的，`audio.caption` 没加进去（要 9 种语言的名称和说明、Playground 表单）。
- **大文件**：资源物化在切片之前，Zone 对象上限 32 MiB，几分钟的 WAV 整曲会先被拒；MP3 没问题。
- **合同版本**：见上文 `aicc-krpc` 一条。
- **Chat Completions 错误码修复**已在代码里、未部署到本机 Zone。
- DV 留下的状态：本机 Zone 的 AICC 是这份未提交代码；实例 `futga-local-dv` 和本机目录覆盖里的 FUTGA metadata 还在（后端已停，调用会失败）；不要时删掉实例和 `/opt/buckyos/etc/aicc/driver_metadata/local/` 下的三个文件后 `service.reload_settings`。原二进制备份在会话 scratchpad（会被清理）。
