# AICC 模型目录树设计 

本文档是 `aicc_router.md` 的配套设计,定义 AICC 标准化的:

1. **API Type 枚举**:Provider 必须从这个有限集合声明能力,新增需主版本升级。
2. **一级逻辑目录**:用户/Agent 调用 AICC 时使用的 namespace。
3. **厂商规格、模型家族与物理 instance**:LLM 通过 `items` 引用规格和固定家族预设，非 LLM 保留原有挂点设计。

LLM 实现更新：2026-09-25，依据 `service/model_defaults.rs` 头部契约；非 LLM 内容保留 2026-04-24 基线。2026-11-29 起，默认逻辑树的数据（任务节点、用途、功能到规格的权重、媒体家族权重、兜底 LLM 的边）是元数据配置项 `logical_tree/default`，随配置订阅整体更新，见文末[默认逻辑树配置项](#默认逻辑树配置项2026-11-29)；`model_defaults.rs` 头部只保留约束这份数据的设计契约。以下 LLM 结构已实现，离线验收见 [实现报告](model_driver_v2_implementation.md)，字段与 OpenAI 示例见 [Metadata 目标契约](driver_metadata_schema.md#llm-target-contract-vendor-specifications-and-model-families)。

---

## 一、API Type 枚举(必要项)

API Type 决定 request/response schema。**Provider 不能自定义 api_type**,必须从下表选择;同一精确模型可声明多个 api_type。

### 1.1 文本类

| api_type | 输入 | 输出 | 说明 |
|---|---|---|---|
| `llm` | `messages[]`(可含 image/audio block) | `message` + 可选 `tool_calls` | 主流 chat completion,事实标准 |
| `embedding.text` | `string \| string[]` | `number[][]` | 文本/代码 embedding |
| `embedding.multimodal` | `text \| image \| (text+image)` | `number[][]` | CLIP 类跨模态 embedding |
| `decision` | `state, questions[]` | `answers[]`（保留概率） | 独立混合类型问题求值 |
| `rerank` | `query, docs[]` | `score[]` | Cross-encoder 重排序 |

### 1.2 图像类

| api_type | 输入 | 输出 | 说明 |
|---|---|---|---|
| `image.txt2img` | `prompt + 参数` | `image` | 文生图 |
| `image.img2img` | `image + prompt + 参数` | `image` | 图生图/编辑 |
| `image.inpaint` | `image + mask + prompt` | `image` | 局部重绘 |
| `image.upscale` | `image + scale_factor` | `image` | 超分 |
| `image.bg_remove` | `image` | `image`(带 alpha) | 抠图 |
| `vision.ocr` | `image` | `[{bbox, text, confidence}]` | OCR(结构化输出) |
| `vision.caption` | `image` | `string` | 图像描述(短文本) |
| `vision.detect` | `image + 可选 classes[]` | `[{bbox, label, score}]` | 目标检测 |
| `vision.segment` | `image + 可选 prompt` | `mask[]` | 分割(SAM 类) |

注:图像**理解**走 `vision.*`(结构化输出);若希望模型返回自由文本(如 VQA),走 `llm.chat` 并在 `messages` 中传 image block。

### 1.3 音频类

| api_type | 输入 | 输出 | 说明 |
|---|---|---|---|
| `audio.tts` | `text + voice contract` | `audio` | Provider/模型无关的文转语音 |
| `audio.asr` | `audio` | `text + 可选 timestamps` | 语音识别(转录/字幕) |
| `audio.music` | `prompt + duration` | `audio` | 音乐生成 |
| `audio.enhance` | `audio + 任务参数` | `audio` | 降噪、人声分离、混响去除 |

### 1.4 视频类

| api_type | 输入 | 输出 | 说明 |
|---|---|---|---|
| `video.generate` | `prompt? + conditions[] + output?` | `videos[]` | 视频生成：文本、首尾帧（`keyframe`）、参考图/视频/音频 |
| `video.edit` | `video + prompt` | `videos[]` | 视频编辑/风格转换 |
| `video.extend` | `video + prompt` | `videos[]` | 视频续写 |
| `video.upscale` | `video + scale` | `videos[]` | 视频超分 |

视频请求、条件与能力合同见 [统一视频生成协议](video_generation.md)。

### 1.5 Agent Runtime Support 类

| api_type | 输入 | 输出 | 说明 |
|---|---|---|---|
| `agent.computer_use` | `screenshot + 任务` | `action[]`(click/type/scroll) | 桌面/浏览器操作 |

这个方向还在高速发展，占位为主
---

## 二、一级逻辑目录与 API Type 对应

每个一级目录是一个 namespace,声明该 namespace 下叶子节点支持的 api_type 集合。目录之间没有 fallback：目录无候选就返回无候选，不扩大到父目录或其他目录；唯一内置的例外是默认关闭的兜底 LLM `llm.fallback`。其中默认逻辑树标为 `usecase` 的 36 个任务节点是用户在用途表里看到和调整的“用途”，其中 19 个标为必备（`essential`，只有它们没有模型时报警）（预装版本的数目；订阅更新可以增删用途，见文末）；系统不自动换模型，换模型只来自用途上手工打开的“不可用时”策略，且只在同 api_type 内进行（见 [aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)、[§11](aicc_router.md#11-用途表与配置层次)）。

| 一级目录 | 默认 api_type | 换模型的注意事项 | 默认调度 profile |
|---|---|---|---|
| `llm` | `llm` | namespace-only；13 个功能目录是用途，除 `compose` 外静态无模型时可由兜底 LLM 提供 | 功能目录分别配置 |
| `embedding` | `embedding.text`、`embedding.multimodal` | 向量空间不通用：不可用时策略宜只用 `same_model` | latency_first |
| `decision` | `decision` | — | balanced |
| `rerank` | `rerank` | — | latency_first |
| `image` | `image.*`、`vision.*` | — | quality_first |
| `audio` | `audio.*` | 音色/语种不能跨：`audio.tts` 宜只用 `same_model` | latency_first(tts/asr)、quality_first(music) |
| `video` | `video.*` | 异步任务只在拿到 remote task ID 之前允许切换 | quality_first |
| `multimodal` | (any-to-any,占位) | — | — |
| `agent_runtime` | `agent.*` | 跨 sandbox 环境状态不通用：宜保持 `none` | reliability_first |

### 2.1 `llm` 子目录

```
llm
├── chat       # 通用对话(默认入口)，各家主力模型，可联网搜索
├── plan       # 高质量规划(Agent 用)，各家旗舰，不联网
├── code       # 代码任务，不联网
├── write      # 文字工作，不联网
├── find       # 本地查找（配合本地文件索引/检索工具），要求 tool call，不联网
├── research   # 网络研究，各家旗舰，可联网搜索
├── explore    # 网络查找，可联网搜索
├── translate  # 翻译
├── summarize  # 总结/抽取，本地优先
├── swift      # 极速响应(一次性判断，关闭或降低思考)
├── vision     # 需要传图的对话(VLM)，可联网搜索
├── media      # 媒体文件理解（音视频输入尚未进入 LLM 接口，目前按图片/文档门槛）
├── compose    # 作曲：返回乐谱文本，不是音频；专用用途，只接受规格 gpt-compose 的成员（aicc_router.md §11.1）
└── fallback   # 兜底 LLM：默认关闭；管理员打开后为静态无模型的 LLM 用途提供模型（compose 除外）
```

2026-11-30 起每个用途的默认排序按“必备模型”表：权重分档 5 = 各家都能用时（美国）的默认，4 = 因 KYC 可能用不了的厂商（OpenAI、Anthropic、Google、xAI）的其余候选，3 = 这四家都用不了时（全球）的默认，2 = 其他厂商，1 及以下 = 开放权重部署组。每家 LLM 厂商原则上挂入所有 `llm.*` 用途（`llm.compose` 除外）；用途门槛（`min_line`）不满足的在运行时筛掉。

支持的 api_type：`llm`。纯文本 completion 由调用方转换为单条 message，不定义独立 api_type。

### 2.2 `embedding` 子目录

```
embedding
├── text          # 通用文本
├── multilingual  # 多语种
├── code          # 代码
└── multimodal    # 跨模态(CLIP/SigLIP)
```

### 2.3 `rerank` 子目录

```
rerank
├── general       # 通用 rerank
└── multilingual  # 多语种 rerank
```

### 2.4 `image` 子目录

```
image
├── txt2img       # api_type: image.txt2img
├── img2img       # api_type: image.img2img
├── inpaint       # api_type: image.inpaint
├── upscale       # api_type: image.upscale
├── bg_remove     # api_type: image.bg_remove
├── ocr           # api_type: vision.ocr
├── caption       # api_type: vision.caption
├── detect        # api_type: vision.detect
└── segment       # api_type: vision.segment
```

### 2.5 `audio` 子目录

```
audio
├── tts           # api_type: audio.tts
├── asr           # api_type: audio.asr
├── music         # api_type: audio.music
└── enhance       # api_type: audio.enhance
```

### 2.6 `video` 子目录

```
video
├── generate      # api_type: video.generate
├── edit          # api_type: video.edit
├── extend        # api_type: video.extend
└── upscale       # api_type: video.upscale
```

### 2.7 `agent_runtime` 子目录

```
agent_runtime
├── computer_use   # api_type: agent.computer_use

```

---

## 三、模型逻辑挂点与物理型号索引

### LLM 设计约定（目标）

- **功能目录**如 `llm.plan`、`llm.chat`，通过带偏好权重的 item 引用厂商规格。功能目录不直接接收 inventory 的 exact model，也不使用通用 Auto/Hybrid 按能力自动吸入模型。
- **规格目录**由每个原厂 Model Driver 的 `specs` 独立声明，路径为 `llm.{spec.id}`。规格名不带版本号；既可以是产品线，也可以是 code/highspeed 等专用规格，没有跨厂商统一档位。
- **模型家族目录**通常为 `llm.{归一化官方模型ID}`，如 `llm.gpt-5-6-sol`；它是确定官方模型的可选择入口，也是多个物理 instance 的汇集处。官方 ID 中的小数点等分隔符归一为连字符，保留原始 ID 用于匹配/调用，并校验与功能、规格和其他家族的重名。
- **固定思考预设**表示为 `llm.gpt-5-6-sol:high`；`:high` 是预设选择器，不是逻辑子目录。模型条目通过主规格及 `additional_specs` 明确每个规格采用的预设和权重，家族直选的默认预设另行声明。只能声明实际支持的强度；`none`、`thinking`、`native` 分别表示关闭、仅开关的开启、不可调原生行为。
- **物理 instance**沿用 exact model 身份，例如 `gpt-5.6-sol:reasoning-high@provider-a`。不同渠道的模型名先由 Provider Rules/discovery 归一到同一官方身份，才能共享家族。渠道不支持所需预设时跳过该实例，不能静默换成另一个思考强度。
- 自定义 Provider 没有专用 Rules、且使用协议族默认 Adapter 时，复用该协议默认 Rules 中匹配模型的思考强度映射，生成可执行的家族预设。`reasoning-high` 属于 AICC 的精确模型身份，请求发往远端时仍使用原始模型名，并单独传递协议要求的思考参数。
- **能力约束与偏好分开**：家族、预设和实例仍必须通过原任务/request 的能力、库存、Provider 状态及策略筛选；能力合格不等于可以绕过规格归属。

### 3.1 `llm` 规格、家族与实例

以下是 OpenAI 目标结构的局部示意。五个通用规格为 `gpt-nano/mini/standard/pro/max`，`gpt-codex` 是额外的专用规格；`gpt-compose` 只供 `llm.compose` 引用，成员是经过作曲验证的模型。具体归档以 `model_defaults.rs` 头部设计为准，规格由 metadata 声明，功能权重在默认逻辑树配置项的 `overlay` 里。

```text
llm
├── plan
│   └── gpt_pro -> llm.gpt-pro (2.3，功能偏好)
├── gpt-nano                  [规格；可为空]
├── gpt-mini                  [规格；可为空]
├── gpt-standard              [规格；可为空]
├── gpt-pro                   [规格]
│   ├── llm.gpt-5-6-sol -> llm.gpt-5-6-sol:high (56，metadata llm.weight)
│   └── llm.gpt-5-5-pro -> llm.gpt-5-5-pro:high (55，metadata llm.weight)
├── gpt-max                   [规格；可为空]
├── gpt-codex                 [专用规格；可为空]
├── gpt-5-6-sol               [动态家族]
│   └── :high                [固定预设；不是 .high 子目录]
│       ├── provider_a -> gpt-5.6-sol:reasoning-high@provider-a
│       └── provider_b -> gpt-5.6-sol:reasoning-high@provider-b
└── gpt-5-5-pro               [动态家族]
    └── :high
        └── provider_a -> gpt-5.5-pro:reasoning-high@provider-a
```

上图假设两个 Provider 的调用 ID 相同；渠道 ID 不同时，exact target 使用各自真实 ID，家族仍按官方身份合并。`56/55` 是 model-driver metadata 为各模型声明的 `llm.weight`，Registry 原样写入规格到家族的默认 item 权重，路由不从模型名解析版本；该权重只在同一规格内比较，不与功能偏好 `2.3` 相乘，也不与其它规格或厂商的权重比较，因此不同系列重复使用 `55` 没有冲突。多个 Provider 不增加规格到家族的引用次数或权重；家族到 instance 的默认权重为 `1.0`。两层权重都可通过 `item_overrides` 覆盖（只改权重，不改成员归属），覆盖值、默认值及来源在目录视图和 trace 中可见。

零 Provider 时只保留功能目录、声明的规格及功能到规格的引用。metadata 与有效 inventory 相交后才创建家族及预设；最后一个对应实例消失时删除动态家族和引用，规格恢复为空。官方 Provider 下线不删除其他渠道仍可提供的家族，也不删除其模型定义。

选择分两阶段。阶段一逐层展开：功能目录、规格、家族预设各自只展开本层可用 item 中权重最大的一组，并列全部展开；某组没有任何静态可用的候选（无库存、admission 不满足、未启用、凭据未配置或被策略硬过滤）时才尝试同层下一权重组，全部不可用则该目录为空；健康、熔断、冷却等运行状态不参与，权重不是故障时的切换顺序。同权重规格不按规格 ID 提前淘汰，而是各自展开后共同进入阶段二。阶段二把展开得到的合格 instance 合并成候选池，按调度 profile（默认 `balanced`；`llm.summarize`、`llm.translate`、`llm.fallback` 原来的 `cost_first` 已删除，改为 `balanced`）选择，策略项全部相同时按默认顺序（配置书写顺序；家族按路径、instance 按 exact model 名）。`stability = experimental` 只是准入条件：请求未允许实验版时硬过滤，允许后不再被隐式排在稳定版之后。执行失败后不切换到池内其它候选；只有用途打开了“不可用时”策略，才把原 Provider 当作停用重新路由一次。用户层或策略组为用途选定的精确模型不经过这两个阶段（[aicc_router.md §11.3](aicc_router.md#113-求值)）。

任务、规格、家族之间没有 fallback；`llm` 不收集模型。所有用途的“不可用时”默认 `none`。`llm.fallback`（兜底 LLM）默认关闭，内容是默认逻辑树里的小模型规格（按“廉价快速档 4.0 > 性价比档 3.0 > 标准档 2.0 > 高档/特化 1.0”分层）；管理员打开后，默认逻辑树里标了 `fallback_llm` 的 LLM 用途（预装版本 12 个）中静态上没有候选的改由它提供，只带请求自身的硬要求，不带原用途的门槛；Provider 故障不会转到它。家族、规格直选使用声明的预设，不自动升级其他家族。每个规格须被功能引用或标记 `direct_only`，后者不能通过功能或兜底 LLM 暗中接入（`llm.fallback` 只引用非 `direct_only` 规格）。

以下非 LLM 家族目录保留原有设计，不套用本节的规格规则。

### 3.2 `embedding` 家族目录

```
embedding
├── openai         # text-embedding-3-{small,large}
├── voyage         # voyage-3, voyage-code-3
├── cohere         # cohere-embed-v4
├── jina           # jina-embeddings-v4, jina-clip-v2
├── bge            # bge-m3, bge-large(开源)
├── e5             # multilingual-e5-large(开源)
├── nomic          # nomic-embed-text-v2(开源)
├── granite        # granite-embedding(IBM 开源)
└── qwen_embed     # qwen3-embedding(开源)
```

#### 热门挂载

| 精确模型 | 家族 | 任务挂载 |
|---|---|---|
| `text-embedding-3-large@openai` | openai | embedding.text |
| `voyage-3@voyageai` | voyage | embedding.text、embedding.multilingual |
| `voyage-code-3@voyageai` | voyage | embedding.code |
| `cohere-embed-v4@cohere` | cohere | embedding.text、embedding.multilingual |
| `jina-embeddings-v4@jina` | jina | embedding.text、embedding.code |
| `jina-clip-v2@jina` | jina | embedding.multimodal |
| `bge-m3@local` | bge | embedding.text、embedding.multilingual |
| `qwen3-embedding-8b@local` | qwen_embed | embedding.text、embedding.multilingual |

### 3.3 `rerank` 家族目录

```
rerank
├── cohere         # cohere-rerank-v3.5
├── voyage         # voyage-rerank-2
├── jina           # jina-reranker-v3
└── bge_rerank     # bge-reranker-v2-m3(开源)
```

### 3.4 `image` 家族目录

```
image
├── flux           # Black Forest Labs FLUX 系列
├── flux_kontext   # FLUX Kontext(图像编辑专用)
├── seedream       # ByteDance Seedream
├── imagen         # Google Imagen
├── gpt_image      # OpenAI gpt-image-1 / dall-e
├── ideogram       # Ideogram(强文本渲染)
├── recraft        # Recraft(SVG/设计向)
├── qwen_image     # Alibaba Qwen-Image
├── sd             # Stable Diffusion 系列(SDXL、SD 3.5)
├── topaz          # Topaz(超分专精)
├── real_esrgan    # Real-ESRGAN(开源超分)
├── codeformer     # CodeFormer(人脸修复)
└── sam            # Segment Anything(分割)
```

#### 热门挂载

| 精确模型 | 家族 | 任务挂载 |
|---|---|---|
| `flux-1.1-pro@bfl` | flux | image.txt2img |
| `flux-dev@local` | flux | image.txt2img |
| `flux-schnell@local` | flux | image.txt2img(swift 场景) |
| `flux-kontext-pro@bfl` | flux_kontext | image.img2img、image.inpaint |
| `flux-fill@bfl` | flux | image.inpaint |
| `seedream-5.0@bytedance` | seedream | image.txt2img、image.img2img |
| `imagen-4@google` | imagen | image.txt2img |
| `gpt-image-1@openai` | gpt_image | image.txt2img、image.img2img |
| `ideogram-v3@ideogram` | ideogram | image.txt2img(海报、文字向) |
| `recraft-v4@recraft` | recraft | image.txt2img(SVG) |
| `qwen-image-2-pro@alibaba` | qwen_image | image.txt2img、image.img2img |
| `sdxl@local` | sd | image.txt2img |
| `sd-3.5-large@local` | sd | image.txt2img |
| `topaz-image-upscale@topaz` | topaz | image.upscale |
| `real-esrgan@local` | real_esrgan | image.upscale |
| `gfpgan@local` | codeformer | image.img2img(人脸) |
| `sam-2@meta` | sam | vision.segment |
| `florence-2@microsoft` | — | vision.ocr、vision.caption、vision.detect |
| `paddleocr@local` | — | vision.ocr |
| `rmbg-2@bria` | — | image.bg_remove |

### 3.5 `audio` 家族目录

```
audio
├── elevenlabs     # ElevenLabs(高质量 TTS)
├── openai_audio   # OpenAI TTS / Whisper
├── kokoro         # Kokoro TTS(开源轻量)
├── fish_speech    # Fish Speech(开源)
├── whisper        # Whisper 系列(开源 ASR)
├── parakeet       # NVIDIA Parakeet(开源 ASR)
├── sensevoice     # Alibaba SenseVoice(开源 ASR,多语种)
├── suno           # Suno(音乐)
├── udio           # Udio(音乐)
├── lyria          # Google Lyria(音乐)
├── musicgen       # Meta MusicGen(开源音乐)
├── stable_audio   # Stable Audio(开源音乐)
└── demucs         # Demucs(音源分离)
```

#### 热门挂载

| 精确模型 | 家族 | 任务挂载 |
|---|---|---|
| `eleven-v3@elevenlabs` | elevenlabs | audio.tts |
| `tts-1-hd@openai` | openai_audio | audio.tts |
| `kokoro-82m@local` | kokoro | audio.tts(本地 swift) |
| `whisper-large-v3@local` | whisper | audio.asr |
| `whisper-1@openai` | whisper | audio.asr |
| `parakeet-tdt@local` | parakeet | audio.asr(英文低延迟) |
| `sensevoice-small@local` | sensevoice | audio.asr(多语种) |
| `suno-v5@suno` | suno | audio.music |
| `lyria-3-pro@google` | lyria | audio.music |
| `musicgen-large@local` | musicgen | audio.music |
| `demucs-v4@local` | demucs | audio.enhance |

### 3.6 `video` 家族目录

```
video
├── seedance       # ByteDance Seedance
├── kling          # Kling(快手)
├── wan            # Alibaba Wan
├── sora           # OpenAI Sora
├── veo            # Google Veo / Lyria
├── pixverse       # PixVerse
├── grok_imagine   # xAI Grok Imagine Video
├── hunyuan_video  # Tencent Hunyuan Video(开源)
├── mochi          # Genmo Mochi(开源)
└── topaz_video    # Topaz Video(超分)
```

#### 热门挂载

| 精确模型 | 家族 | 任务挂载 |
|---|---|---|
| `seedance-2.0@bytedance` | seedance | video.generate |
| `kling-3.0@kling` | kling | video.generate |
| `kling-3.0-omni@kling` | kling | video.edit |
| `wan-2.7@alibaba` | wan | video.generate |
| `sora-2@openai` | sora | video.generate |
| `veo-3@google` | veo | video.generate |
| `pixverse-v5@pixverse` | pixverse | video.generate |
| `grok-imagine-video@xai` | grok_imagine | video.extend |
| `hunyuan-video@local` | hunyuan_video | video.generate |
| `topaz-video-upscale@topaz` | topaz_video | video.upscale |

各模型在 `video.generate` 下支持哪些条件（纯文本、首帧、首尾帧、参考素材）以及能否挂到 `video.edit`，以模型能力合同为准；当前 Provider 支持矩阵见 [video_generation.md](video_generation.md) §7。


---

## 四、全局 routing config 示意

以下沿用本文 YAML 展示形式说明功能到规格的偏好，不是当前公共 DTO 的可直接写入配置；LLM 部分为新设计，非 LLM 示例保留原基线。实际配置是 `services/aicc/settings.routing`，模型树只有 factory / system 两层，见 [冻结设计](frozen_model_driver_and_logical_model_fs.md)；用户层和策略组只改用途的两格，见 [aicc_router.md §11](aicc_router.md#11-用途表与配置层次)。规格及动态家族由 metadata/inventory 生成，无须在路由偏好里重复声明。

```yaml
routing_config:
  schema_version: 1
  revision: 0
  default_profile: balanced
  
  logical_tree:
    # ===== LLM：局部示意，其余功能权重见 driver_metadata/logical-tree/default.logical-tree.json =====
    llm.chat:
      items:
        - { name: gpt_standard, target: llm.gpt-standard, weight: 2.2 }
        - { name: gpt_mini, target: llm.gpt-mini, weight: 1.4 }

    llm.plan:
      items:
        - { name: gpt_max, target: llm.gpt-max, weight: 3.2 }
        - { name: gpt_pro, target: llm.gpt-pro, weight: 3.1 }
      profile: quality_first

    llm.code:
      items:
        - { name: gpt_codex, target: llm.gpt-codex, weight: 3.2 }
        - { name: gpt_standard, target: llm.gpt-standard, weight: 3.0 }

    llm.swift:
      items:
        - { name: gpt_nano, target: llm.gpt-nano, weight: 1.1 }
      profile: latency_first

    # ===== Embedding =====
    embedding.text:
      items:
        - { name: bge, target: bge-m3@local, weight: 2.0 }
        - { name: voyage, target: voyage-3@voyageai, weight: 2.0 }
        - { name: openai, target: text-embedding-3-large@openai, weight: 1.0 }

    # ===== Image =====
    image.txt2img:
      items:
        - { name: seedream, target: image.seedream, weight: 2.0 }
      profile: quality_first

    image.img2img:
      items:
        - { name: kontext, target: image.flux_kontext, weight: 2.0 }
        - { name: gpt_img, target: gpt-image-1@openai, weight: 2.0 }

    image.upscale:
      items:
        - { name: topaz, target: image.topaz, weight: 2.0 }
        - { name: esrgan, target: image.real_esrgan, weight: 1.0 }

    # ===== Audio =====
    audio.tts:
      items:
        - { name: eleven, target: eleven-v3@elevenlabs, weight: 2.5 }
        - { name: openai, target: tts-1-hd@openai, weight: 2.0 }
        - { name: kokoro, target: kokoro-82m@local, weight: 1.0 }
      profile: latency_first

    audio.asr:
      items:
        - { name: whisper_local, target: whisper-large-v3@local, weight: 2.5 }
        - { name: sensevoice, target: sensevoice-small@local, weight: 2.0 }
        - { name: whisper_api, target: whisper-1@openai, weight: 1.0 }
      profile: latency_first

    # ===== Video =====
    video.generate:
      items:
        - { name: kling, target: kling-3.0@kling, weight: 2.5 }
        - { name: seedance, target: seedance-2.0@bytedance, weight: 2.5 }
        - { name: veo, target: veo-3@google, weight: 2.0 }
        - { name: sora, target: sora-2@openai, weight: 2.0 }
      profile: quality_first


  policy:
    local_only: false
    blocked_provider_instances: []

  # 管理员层的用途表（routing.usecases）；用户层和策略组同形状，存 AICC RDB
  usecases:
    llm.code:
      on_unavailable: next_model     # 默认 none；不另配目标，按默认路由停用原 Provider 后重算
    embedding.text:
      on_unavailable: same_model     # 向量空间不通用，只换 Provider 不换模型
    llm.fallback:
      enabled: true                  # 兜底 LLM，默认关闭
```

LLM 目标中，功能 item 只引用已声明规格；Provider inventory 的物理实例归入动态家族预设，不直接挂入功能目录。管理员调整偏好后仍须通过规格引用和图校验。

---

## 五、给 v0.4 的待办

1. **多语种 TTS 的目录细分**:`audio.tts` 当前没有按语种区分,但 `eleven-v3` 和 `kokoro-82m` 的语种支持差异巨大。考虑在 `attributes.languages` 上做硬过滤。
2. **图像家族中模型变体的层级**:如 `flux-dev` / `flux-schnell` / `flux-1.1-pro` 都属于 `flux` 家族,但延迟和质量差一档。应在 attributes 中加 `tier: flagship/mid/swift`。
3. **`agent_runtime` 的切换语义**:跨 sandbox 的环境状态不通用(local Docker 启动的容器在云端 E2B 看不到),因此“不可用时”宜保持 `none`,并在 Provider 层做"会话级 sandbox 粘性"。
4. **多模态 any-to-any 的 schema 收敛**:暂时让 OpenAI GPT 角色挂点、`llm.gemini-pro`、`llm.qwen-max` 这类逻辑挂点各自挂多个目录。等业界 API 形态收敛后再考虑合并 namespace。

## Decision 逻辑入口（2026-09-25）

一级入口新增 `decision`，采用非 LLM Hybrid 挂点，不回退，调度 profile 为 `balanced`（2026-11-27 前为 `cost_first`）。零 Provider 时保留目录但无候选。TypeSafe 模型挂点为 `decision`、`decision.typesafe` 与模型子路径，不归入 LLM 规格或 effort。题型、结构化输入与容量约束在逻辑、exact 和 preview 路由均生效。完整契约、示例及核验来源见 [Decision API](decision_api.md)。


## 默认逻辑树配置项（2026-11-29）

默认逻辑树是元数据配置项 `logical_tree/default`，文件 `src/frame/aicc/driver_metadata/logical-tree/default.logical-tree.json`，整棵树一个文件，整项更新（[配置订阅 TODO §8](../../notepads/aicc-config-subscription-todo.md)）。它和 Model Driver 一样预装进二进制（`build.rs` 嵌入），可以被订阅内容、本机目录 `etc/aicc/driver_metadata/local/logical-tree/` 或 system-config `services/aicc/driver_metadata` 的 `logical_trees` 整项覆盖。`ModelRegistry` 每次收敛都从生效配置里的这一项重建（`service/model_defaults.rs` 的 `default_logical_tree()`、`assemble_registry()`），不另设触发。

原来写在 `model_defaults.rs` 里的 `builtin_logical_model_definitions()`、`builtin_logical_tree_overlay()` 和 `MEDIA_FAMILIES` 已一次性导出成这个文件后删除，JSON 是唯一事实源。导出时证明了两边建出的注册表逐字段相同（无 Provider 和“每个内置模型一个合成 Provider”两种库存）；之后的回归是 `service/logical_tree_tests.rs` 对 `service/logical_tree_registry.golden` 的比对。

### 格式

```json
{
  "format": "buckyos.aicc.logical-tree-catalog",
  "schema_version": 1,
  "catalog_id": "default",
  "tasks": [
    {"path": "llm", "api_type": "llm", "mount_mode": "manual", "scheduler_profile": "balanced", "tier": "general"},
    {"path": "llm.plan", "api_type": "llm", "usecase": true, "fallback_llm": true, "min_line": {"tool_call": true, "json_schema": true, "min_context_tokens": 32768}, "mount_mode": "manual", "scheduler_profile": "quality_first", "tier": "pro"},
    {"path": "image.txt2img.flux", "api_type": "image.txt2img", "mount_mode": "manual", "scheduler_profile": "quality_first"}
  ],
  "overlay": {
    "logical_tree": {
      "llm": {"children": {"plan": {"items": [{"name": "gpt_max", "target": "llm.gpt-max", "weight": 3.2}]}}},
      "image": {"children": {"txt2img": {"items": [{"name": "flux", "target": "image.txt2img.flux", "weight": 1.9}]}}}
    }
  }
}
```

没有 `revision_seq`，新旧由配置订阅的 `iat` 决定。

| 字段 | 含义 |
| --- | --- |
| `tasks[].path` | 任务节点路径；每段只用小写字母、数字、`_`、`-` |
| `tasks[].api_type` | 必须属于路径的命名空间（`agent.computer_use` 属于 `agent_runtime`） |
| `tasks[].usecase` | 用途表的一行。用途表按 `tasks` 的顺序列出用途，`llm.fallback` 一行总在最后 |
| `tasks[].essential` | 必备用途：AI Center 只在必备用途没有模型时报警，其他用途没有模型只显示、不报警。只能写在用途上，`llm.fallback` 不能是必备 |
| `tasks[].web_search` | 只用于 LLM 任务：请求要求联网搜索时，这个用途向支持搜索的模型开放云端搜索；没写的 LLM 任务一律禁用搜索（规格、家族同样禁用）。预装版本是 `llm.chat`、`llm.research`、`llm.explore`、`llm.vision` |
| `tasks[].fallback_llm` | 唯一的兜底边：兜底 LLM 打开时，这个用途静态上没有候选就由 `llm.fallback` 提供。只能写在 LLM 用途上，需要有用途 `llm.fallback`；没有别的 fallback 字段 |
| `tasks[].min_line` | 硬要求，`ModelRequirement` 的规范写法：只写为 `true` 的能力位和数值门槛。拼错的字段或写成 `false` 的能力位都被拒绝，避免一个门槛被悄悄丢掉 |
| `tasks[].mount_mode` | `manual` 或 `hybrid`；LLM 任务必须是 `manual`（只经规格接入模型） |
| `tasks[].scheduler_profile` | 调度 profile，如 `balanced`、`quality_first`、`latency_first` |
| `tasks[].tier` | 展示档位，可省略 |
| `overlay.logical_tree` | 与 `AiccRouteOverlay.logical_tree` 同形，每层一个路径段；节点只有 `items` 和 `children` |
| `items[]` | `{name, target, weight}`。`target` 是规格 `llm.<spec>`，或同一命名空间里的另一个任务（媒体家族，如 `image.txt2img.flux`）；`weight` 有限且不小于 0。规格后可带思考预设 `llm.<spec>:<effort>`（如 `llm.gpt-mini:high`、`llm.deepseek-flash:none`）：这个用途经该规格选到的每个家族都改用这一档，家族不支持这一档就跳过（落到规格里下一个权重组），不会换成别的档；不写就用 metadata 给规格绑定的档 |
| `overlay.global_exact_model_weights`、`overlay.provider_weights` | 与 `AiccRouteOverlay` 同义；预装版本不写 |

### 校验

构建 `CatalogSnapshot` 时检查（`catalog/logical_tree.rs`），不通过则这一项被拒绝；订阅时整份快照被拒，生效配置不变：

1. `format`、`schema_version` 正确，`catalog_id` 只能是 `default`，未知字段一律拒绝。
2. 任务路径合法且不重复，`api_type` 与路径命名空间一致，LLM 任务是 `manual`，`fallback_llm` 只在 LLM 用途上并且有用途 `llm.fallback`。
3. 有 `items` 的节点必须是任务，`llm` 命名空间本身不能有 `items`，没有 `items` 的节点必须有 `children`。
4. item 名在节点内唯一，权重有限且非负；`target` 只能是 `llm.<spec>` 或 `llm.<spec>:<effort>`（`effort` 是 `none`、`low`、`high` 等已知档位；不能是任务、家族或精确模型 `model@provider`），或同命名空间的另一个任务；任务之间的引用不能成环。
6. `essential` 只能写在用途上且不能是 `llm.fallback`；`web_search` 只能写在 LLM 任务上。
5. 任务路径不能与同一快照里 Model Driver 的规格路径（`llm.<spec>`）或模型家族路径同名，所以运行时不会因为同名在建注册表时失败。

### 运行时

- **悬空引用**：`items` 引用的规格没有任何当前 Model Driver 声明时（例如本机覆盖删掉了某个规格，或树先于 Model Driver 更新），这一条被忽略，注册表照常建出；每条记一次事件 `logical_reference_dangling`（`details.item` 为 `路径/item 名`，`details.target` 为规格），恢复时记 `logical_reference_recovered`。做法与路由调整失效的 `routing_command_stale` 相同，但不进“需要处理”列表。
- **用途被删除或改名**：管理员层、分配给用户的策略组、用户层、App 和会话绑定的策略组里引用这个用途的设置都保留，不删除，请求不再使用它们。`routing.usecases` 在表尾为每个这样的用途给出一行：`removed: true`、`coverage: uncovered`、`coverage_reason: usecase_removed`，`layers` 列出各层保留的值；用途卡片显示“这个用途已不存在”，编辑弹窗只能删除这一视角保存的设置（`routing.usecase.set` 只带 `clear` 时放行，其余写入仍报 `unknown usecase`）。管理员层引用了已不存在的用途时记一次事件 `usecase_removed`，用途回来时记 `usecase_restored`，做法同“所选模型已不可用”（`usecase_model_missing`）。
- **缺少 `default`**：只有手工拼的 catalog 会这样（预装版本总有这一项）。`CatalogSnapshot` 本身仍然合法，但服务建不出注册表，报 ``the metadata has no logical tree `default` ``；订阅的 `validate_merged` 试建注册表时同样失败，快照被拒。

### 修改方法

直接编辑 JSON，保持现有排版（任务一行一个，item 一行一个），然后在 `src` 下运行 `cargo test -p aicc logical_tree`。注册表 golden 会随之变化：先用 `AICC_LOGICAL_TREE_SNAPSHOT_DUMP=<file>` 导出前后两份比对，确认只有预期的节点变化，再用 `AICC_LOGICAL_TREE_SNAPSHOT_UPDATE=1` 重写 golden。新增规格时同时决定功能引用或标记 `direct_only`（`model_defaults.rs` 头部契约第 7 条），否则注册表构建失败。

## 附录：2026-11-29 导出时的预装逻辑树

下面是导出时 `model_defaults.rs` 头部的树，保留各权重的依据（`[初始值]`、`[低优先级候补]`、图片和视频榜单分数等）。它只记录导出那一刻，不随订阅更新；当前数据以 `default.logical-tree.json` 为准。

```text
logical root（预定义结构；LLM 规格目录初始为空）
├── llm
│   ├── chat [无候选且兜底 LLM 打开时由 llm.fallback 提供]
│   │   ├── gpt_standard -> llm.gpt-standard (2.2)
│   │   ├── claude_sonnet -> llm.claude-sonnet (2.1)
│   │   ├── gemini_flash -> llm.gemini-flash (1.9)
│   │   ├── gpt_mini -> llm.gpt-mini (1.4)
│   │   ├── qwen_plus -> llm.qwen-plus (1.3)
│   │   ├── glm_standard -> llm.glm-standard (1.2)
│   │   ├── kimi_general -> llm.kimi-general (1.2)
│   │   ├── qwen_moe_400b -> llm.qwen-moe-400b (1.15)
│   │   ├── kimi_flagship -> llm.kimi-flagship (1.1)
│   │   ├── qwen_max -> llm.qwen-max (1.1)
│   │   ├── deepseek_flash -> llm.deepseek-flash (1.1)
│   │   ├── glm_flash -> llm.glm-flash (1.1)
│   │   ├── qwen_dense_27b -> llm.qwen-dense-27b (1.1)
│   │   ├── qwen_moe_120b -> llm.qwen-moe-120b (1.05)
│   │   ├── doubao_lite -> llm.doubao-lite (1.0)
│   │   ├── qwen_moe_35b -> llm.qwen-moe-35b (1.0)
│   │   └── minimax_standard -> llm.minimax-standard (0.9)
│   ├── plan [无候选且兜底 LLM 打开时由 llm.fallback 提供]
│   │   ├── gpt_max -> llm.gpt-max (3.2) [初始值]
│   │   ├── gpt_pro -> llm.gpt-pro (3.1)
│   │   ├── gpt_standard -> llm.gpt-standard (3.0)
│   │   ├── claude_fable -> llm.claude-fable (2.6) [初始值]
│   │   ├── claude_opus -> llm.claude-opus (2.5)
│   │   ├── kimi_flagship -> llm.kimi-flagship (2.5)
│   │   ├── gemini_pro -> llm.gemini-pro (2.4)
│   │   ├── qwen_max -> llm.qwen-max (1.8)
│   │   ├── qwen_moe_2t -> llm.qwen-moe-2t (1.7)
│   │   ├── deepseek_pro -> llm.deepseek-pro (1.5)
│   │   ├── doubao_pro -> llm.doubao-pro (1.4)
│   │   ├── glm_standard -> llm.glm-standard (1.3)
│   │   ├── glm_flash -> llm.glm-flash (1.2)
│   │   ├── kimi_general -> llm.kimi-general (1.2)
│   │   ├── qwen_moe_400b -> llm.qwen-moe-400b (1.15)
│   │   ├── minimax_standard -> llm.minimax-standard (1.1)
│   │   ├── qwen_moe_120b -> llm.qwen-moe-120b (1.05)
│   │   └── claude_sonnet -> llm.claude-sonnet (1.0) [低优先级候补]
│   ├── code [无候选且兜底 LLM 打开时由 llm.fallback 提供]
│   │   ├── gpt_codex -> llm.gpt-codex (3.2) [初始值]
│   │   ├── gpt_standard -> llm.gpt-standard (3.0)
│   │   ├── claude_opus -> llm.claude-opus (2.4)
│   │   ├── kimi_flagship -> llm.kimi-flagship (2.1)
│   │   ├── qwen_max -> llm.qwen-max (1.9)
│   │   ├── deepseek_pro -> llm.deepseek-pro (1.8)
│   │   ├── glm_standard -> llm.glm-standard (1.8)
│   │   ├── qwen_moe_2t -> llm.qwen-moe-2t (1.8)
│   │   ├── deepseek_flash -> llm.deepseek-flash (1.7)
│   │   ├── glm_flash -> llm.glm-flash (1.7)
│   │   ├── kimi_code -> llm.kimi-code (1.7)
│   │   ├── kimi_general -> llm.kimi-general (1.7)
│   │   ├── doubao_code -> llm.doubao-code (1.6)
│   │   ├── minimax_standard -> llm.minimax-standard (1.6)
│   │   ├── glm_vision_code -> llm.glm-vision-code (1.5)
│   │   ├── qwen_dense_27b -> llm.qwen-dense-27b (1.3)
│   │   ├── qwen_moe_400b -> llm.qwen-moe-400b (1.3)
│   │   ├── qwen_moe_120b -> llm.qwen-moe-120b (1.2)
│   │   ├── qwen_moe_35b -> llm.qwen-moe-35b (1.1)
│   │   └── claude_sonnet -> llm.claude-sonnet (1.05) [低优先级候补]
│   ├── swift [无候选且兜底 LLM 打开时由 llm.fallback 提供]
│   │   ├── gpt_mini -> llm.gpt-mini (2.0)
│   │   ├── claude_haiku -> llm.claude-haiku (1.9)
│   │   ├── gemini_flash -> llm.gemini-flash (1.8)
│   │   ├── gemini_flash_lite -> llm.gemini-flash-lite (1.6)
│   │   ├── qwen_flash -> llm.qwen-flash (1.5)
│   │   ├── glm_flash -> llm.glm-flash (1.4)
│   │   ├── doubao_mini -> llm.doubao-mini (1.3)
│   │   ├── minimax_highspeed -> llm.minimax-highspeed (1.2)
│   │   ├── qwen_moe_35b -> llm.qwen-moe-35b (1.2)
│   │   └── gpt_nano -> llm.gpt-nano (1.1) [初始值]
│   ├── summarize [无候选且兜底 LLM 打开时由 llm.fallback 提供]
│   │   ├── gpt_mini -> llm.gpt-mini (2.0)
│   │   ├── gemini_flash -> llm.gemini-flash (1.8)
│   │   ├── claude_haiku -> llm.claude-haiku (1.6)
│   │   ├── qwen_flash -> llm.qwen-flash (1.5)
│   │   ├── glm_flash -> llm.glm-flash (1.4)
│   │   ├── doubao_lite -> llm.doubao-lite (1.3)
│   │   ├── minimax_highspeed -> llm.minimax-highspeed (1.2)
│   │   ├── qwen_moe_35b -> llm.qwen-moe-35b (1.2)
│   │   └── qwen_dense_27b -> llm.qwen-dense-27b (1.1)
│   ├── translate [无候选且兜底 LLM 打开时由 llm.fallback 提供]
│   │   ├── gemini_flash -> llm.gemini-flash (1.9)
│   │   ├── gpt_mini -> llm.gpt-mini (1.8)
│   │   ├── claude_haiku -> llm.claude-haiku (1.6)
│   │   ├── qwen_flash -> llm.qwen-flash (1.5)
│   │   ├── glm_flash -> llm.glm-flash (1.4)
│   │   ├── doubao_lite -> llm.doubao-lite (1.3)
│   │   ├── minimax_highspeed -> llm.minimax-highspeed (1.2)
│   │   ├── qwen_dense_27b -> llm.qwen-dense-27b (1.1)
│   │   └── qwen_moe_35b -> llm.qwen-moe-35b (1.1)
│   ├── vision [无候选且兜底 LLM 打开时由 llm.fallback 提供]
│   │   ├── gpt_standard -> llm.gpt-standard (2.2)
│   │   ├── kimi_flagship -> llm.kimi-flagship (2.2)
│   │   ├── gemini_pro -> llm.gemini-pro (2.1)
│   │   ├── minimax_standard -> llm.minimax-standard (2.0)
│   │   ├── claude_opus -> llm.claude-opus (1.9)
│   │   ├── claude_sonnet -> llm.claude-sonnet (1.8)
│   │   ├── qwen_max -> llm.qwen-max (1.6)
│   │   ├── doubao_pro -> llm.doubao-pro (1.5)
│   │   ├── deepseek_flash -> llm.deepseek-flash (1.4)
│   │   ├── glm_flash -> llm.glm-flash (1.4)
│   │   ├── kimi_general -> llm.kimi-general (1.4)
│   │   ├── glm_vision_code -> llm.glm-vision-code (1.35)
│   │   ├── glm_vision -> llm.glm-vision (1.3)
│   │   ├── deepseek_vision -> llm.deepseek-vision (1.2)
│   │   ├── qwen_moe_400b -> llm.qwen-moe-400b (1.2)
│   │   ├── qwen_dense_27b -> llm.qwen-dense-27b (1.15)
│   │   ├── glm_vision_flash -> llm.glm-vision-flash (1.1)
│   │   ├── qwen_moe_120b -> llm.qwen-moe-120b (1.1)
│   │   ├── qwen_moe_35b -> llm.qwen-moe-35b (1.0)
│   │   └── gemini_flash -> llm.gemini-flash (0.95) [低优先级候补]
│   ├── fallback
│   │   [disabled，回退链终点；直接请求 cost_first，从用途回退沿用原用途 scheduler]
│   │   ├── gpt_nano -> llm.gpt-nano (4.0)
│   │   ├── claude_haiku -> llm.claude-haiku (4.0)
│   │   ├── gemini_flash_lite -> llm.gemini-flash-lite (4.0)
│   │   ├── qwen_flash -> llm.qwen-flash (4.0)
│   │   ├── glm_flash -> llm.glm-flash (4.0)
│   │   ├── deepseek_flash -> llm.deepseek-flash (4.0)
│   │   ├── doubao_mini -> llm.doubao-mini (4.0)
│   │   ├── minimax_highspeed -> llm.minimax-highspeed (4.0)
│   │   ├── gpt_mini -> llm.gpt-mini (3.0)
│   │   ├── gemini_flash -> llm.gemini-flash (3.0)
│   │   ├── qwen_plus -> llm.qwen-plus (3.0)
│   │   ├── doubao_lite -> llm.doubao-lite (3.0)
│   │   ├── kimi_general -> llm.kimi-general (3.0)
│   │   ├── qwen_moe_35b -> llm.qwen-moe-35b (3.0)
│   │   ├── qwen_dense_27b -> llm.qwen-dense-27b (3.0)
│   │   ├── gpt_standard -> llm.gpt-standard (2.0)
│   │   ├── claude_sonnet -> llm.claude-sonnet (2.0)
│   │   ├── glm_standard -> llm.glm-standard (2.0)
│   │   ├── deepseek_pro -> llm.deepseek-pro (2.0)
│   │   ├── kimi_flagship -> llm.kimi-flagship (2.0)
│   │   ├── minimax_standard -> llm.minimax-standard (2.0)
│   │   ├── qwen_max -> llm.qwen-max (2.0)
│   │   ├── doubao_pro -> llm.doubao-pro (2.0)
│   │   ├── qwen_moe_120b -> llm.qwen-moe-120b (2.0)
│   │   ├── qwen_moe_400b -> llm.qwen-moe-400b (2.0)
│   │   ├── gpt_pro -> llm.gpt-pro (1.0)
│   │   ├── gpt_max -> llm.gpt-max (1.0)
│   │   ├── gpt_codex -> llm.gpt-codex (1.0)
│   │   ├── claude_opus -> llm.claude-opus (1.0)
│   │   ├── claude_fable -> llm.claude-fable (1.0)
│   │   ├── gemini_pro -> llm.gemini-pro (1.0)
│   │   ├── qwen_moe_2t -> llm.qwen-moe-2t (1.0)
│   │   ├── kimi_code -> llm.kimi-code (1.0)
│   │   ├── doubao_code -> llm.doubao-code (1.0)
│   │   ├── glm_vision -> llm.glm-vision (1.0)
│   │   ├── glm_vision_code -> llm.glm-vision-code (1.0)
│   │   ├── glm_vision_flash -> llm.glm-vision-flash (1.0)
│   │   └── deepseek_vision -> llm.deepseek-vision (1.0)
│   │
│   │   以下规格目录由各厂商 metadata 声明（顺序无含义；均为空，由 metadata + inventory
│   │   动态填充；direct_only 表示未被功能引用、只能按规格名或家族名直选）
│   ├── gpt-nano
│   ├── gpt-mini
│   ├── gpt-standard
│   ├── gpt-pro
│   ├── gpt-max
│   ├── gpt-codex
│   ├── claude-haiku
│   ├── claude-sonnet
│   ├── claude-opus
│   ├── claude-fable
│   ├── gemini-flash-lite
│   ├── gemini-flash
│   ├── gemini-pro
│   ├── qwen-flash
│   ├── qwen-plus
│   ├── qwen-max
│   ├── qwen-moe-2t [集群级文本推理/代码；2.4T-A95B]
│   ├── qwen-moe-400b [大型通用多模态；397B-A17B]
│   ├── qwen-moe-120b [中型通用多模态；122B-A10B]
│   ├── qwen-moe-35b [轻量稀疏多模态；35B-A3B]
│   ├── qwen-dense-27b [中型稠密多模态；27B]
│   ├── glm-flash
│   ├── glm-flashx [direct_only]
│   ├── glm-air [direct_only]
│   ├── glm-airx [direct_only]
│   ├── glm-standard
│   ├── glm-dense-32b [direct_only]
│   ├── glm-x [direct_only]
│   ├── glm-turbo [direct_only]
│   ├── glm-vision
│   ├── glm-vision-code [视觉编程/Agent]
│   ├── glm-vision-flash [轻量视觉]
│   ├── glm-vision-flashx [direct_only]
│   ├── glm-long [direct_only]
│   ├── glm-code [direct_only]
│   ├── glm-character [direct_only]
│   ├── glm-emohaa [direct_only]
│   ├── kimi-flagship
│   ├── kimi-flagship-highspeed [direct_only]
│   ├── kimi-general
│   ├── kimi-code
│   ├── kimi-code-highspeed [direct_only]
│   ├── deepseek-flash
│   ├── deepseek-pro
│   ├── deepseek-vision [视觉实验分支]
│   ├── doubao-mini
│   ├── doubao-lite
│   ├── doubao-pro
│   ├── doubao-code
│   ├── minimax-highspeed
│   └── minimax-standard
├── embedding
│   ├── text
│   └── multimodal
├── rerank
├── image
│   ├── txt2img
│   │   ├── gpt_image -> image.txt2img.gpt_image (3.0) [1381; gpt-image-2 (medium)]
│   │   ├── mai_image -> image.txt2img.mai_image (2.8) [1334; mai-image-2.6]
│   │   ├── grok_image -> image.txt2img.grok_image (2.6) [1302; grok-imagine-image-2.0 (low)]
│   │   ├── reve -> image.txt2img.reve (2.6) [1301; reve-2.1]
│   │   ├── muse_image -> image.txt2img.muse_image (2.5) [1276; muse-image]
│   │   ├── seedream -> image.txt2img.seedream (2.4) [1256; seedream-5.0-pro]
│   │   ├── qwen_image -> image.txt2img.qwen_image (2.4) [1254; qwen-image-3.0-pro]
│   │   ├── gemini -> image.txt2img.gemini (2.3) [1246; gemini-3-pro-image-2k]
│   │   ├── ideogram -> image.txt2img.ideogram (2.1) [1204; ideogram-4.0-quality]
│   │   ├── recraft -> image.txt2img.recraft (1.9) [1169; recraft-v4.1-utility-pro]
│   │   ├── flux -> image.txt2img.flux (1.9) [1162; flux-2-max]
│   │   ├── imagen -> image.txt2img.imagen (1.8) [1148; imagen-ultra-4.0-generate-001]
│   │   ├── glm -> image.txt2img.glm (1.1) [1010; glm-image]
│   │   ├── sd -> image.txt2img.sd (1.0) [938; stable-diffusion-v35-large]
│   │   └── minimax -> image.txt2img.minimax (1.0)
│   ├── img2img
│   │   ├── gpt_image -> image.img2img.gpt_image (3.0) [1461; gpt-image-2 (medium)]
│   │   ├── grok_image -> image.img2img.grok_image (2.8) [1430; grok-imagine-image-2.0 (low)]
│   │   ├── mai_image -> image.img2img.mai_image (2.8) [1429; mai-image-2.6]
│   │   ├── muse_image -> image.img2img.muse_image (2.7) [1402; muse-image]
│   │   ├── seedream -> image.img2img.seedream (2.7) [1394; seedream-5.0-pro]
│   │   ├── gemini -> image.img2img.gemini (2.6) [1390; gemini-3-pro-image-2k]
│   │   ├── reve -> image.img2img.reve (2.6) [1375; reve-2.1]
│   │   ├── qwen_image -> image.img2img.qwen_image (2.2) [1304; qwen-image-2.0-pro-2026-06-22]
│   │   ├── hunyuan_image -> image.img2img.hunyuan_image (2.2) [1302; hunyuan-image-3.0-instruct]
│   │   ├── wan_image -> image.img2img.wan_image (2.2) [1302; wan2.7-image-pro]
│   │   ├── flux -> image.img2img.flux (2.0) [1262; flux-2-max]
│   │   └── minimax -> image.img2img.minimax (1.0)
│   ├── inpaint
│   ├── upscale
│   └── bg_remove
├── vision
│   ├── ocr
│   ├── caption
│   ├── detect
│   └── segment
├── audio
│   ├── tts
│   ├── asr
│   ├── music
│   └── enhance
├── video
│   ├── generate [文本、关键帧与参考条件统一入口；权重取原文生/图生视频榜单较高者]
│   │   ├── minimax_h3 -> video.generate.minimax_h3 (3.0) [1495; minimax-h3]
│   │   ├── gemini_omni -> video.generate.gemini_omni (3.0) [1516; gemini-omni-1.1-flash]
│   │   ├── seedance -> video.generate.seedance (2.9) [1477; dreamina-seedance-2.5-720p]
│   │   ├── wan -> video.generate.wan (2.9) [1480; wan3.0]
│   │   ├── grok_imagine -> video.generate.grok_imagine (2.8) [1456; grok-imagine-video-1.5-720p]
│   │   ├── flux_video -> video.generate.flux_video (2.8) [1449; flux-3-video-20260811]
│   │   ├── muse_video -> video.generate.muse_video (2.7) [1456; muse-video]
│   │   ├── happyhorse -> video.generate.happyhorse (2.7) [1442; happyhorse-1.0]
│   │   ├── sora -> video.generate.sora (2.3) [1368; sora-2-pro]
│   │   ├── vidu -> video.generate.vidu (2.3) [1363; vidu-q3-pro]
│   │   ├── kling -> video.generate.kling (2.3) [1354; kling-v3-pro]
│   │   ├── pixverse -> video.generate.pixverse (2.0) [1299; pixverse-v5.6]
│   │   ├── hailuo -> video.generate.hailuo (1.8) [1262; hailuo-2.3]
│   │   ├── runway -> video.generate.runway (1.5) [1225; runway-gen-4.5]
│   │   ├── hunyuan_video -> video.generate.hunyuan_video (1.5) [1198; hunyuan-video-1.5]
│   │   └── ltx -> video.generate.ltx (1.3) [1159; ltx-2-19b]
│   ├── edit
│   ├── extend
│   └── upscale
└── agent_runtime
    └── computer_use
```
