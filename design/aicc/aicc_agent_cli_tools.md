# AICC Agent CLI Tools

版本：`v0.2`
更新基线：`2026-09-04`

本文定义一组面向 Agent 的 AI 能力 CLI。CLI 是 AICC kRPC API 的薄封装，用于让 Agent 在 shell / workflow / task runner 中直接调用典型 AI 能力，例如：

```bash
gen_image "A precise product photo of a matte black desk lamp." result.png
```

本文不包含原始 LLM 推理类命令。Agent Runtime / SDK 使用 `chat.completions.create` 或对应 Helper，不包装成通用 shell 工具。

相关协议：

- `src/kernel/buckyos-api/src/aicc_client.rs`
- `design/aicc/aicc_api设计.md`
- `design/aicc/maintenance/krpc_aicc_calling_guide.md`

---

## 1. 目标

Agent CLI 的目标是把常用 AI 能力变成可组合、可脚本化、可观察的本地命令：

1. 文生图、图生图、局部重绘、超分、抠图。
2. OCR、图片描述、检测、分割。
3. TTS、ASR、音乐生成、音频增强。
4. 视频生成（文本、首尾帧、参考素材）、视频编辑、续写、超分。
5. provider / quota 等服务辅助查询命令。

CLI 只列出最终结果对用户或交付物有直接意义的能力。`embedding.text`、`rerank` 这类中间计算能力应保留在 SDK / Agent Runtime 内部使用，不作为独立面向 Agent 的短命令暴露。

CLI 不重新定义 AI 协议。每个命令只负责：

1. 把命令行参数转换成对应 method 的请求体。
2. 把本地输入文件转换成 `ResourceRef`。
3. 调用 `/kapi/aicc` 对应 method。
4. 把 artifacts / 文本结果落到本地文件 / stdout。

> 调用路径：CLI 默认走 helper 层（如文生图走 `helper.text_to_image`），由 helper 内部 `route.resolve` + typed inference（`images.generate`）完成；传入的是逻辑模型名。需要强制指定精确模型或调试两阶段时，可显式 `route.resolve` 再 `images.generate(exact_model=...)`。CLI 不构造已删除的 all-in-one `AiMethodRequest`。

---

## 2. 总体约定

### 2.1 命令命名

命令使用短动词 + 能力对象，便于 Agent 直接写 shell：

```bash
gen_image "prompt" result.png
ocr_image page.png result.txt
text_to_speech "text" result.mp3
speech_to_text meeting.mp3 transcript.txt
gen_video "prompt" result.mp4
```

不要求用户记住 AICC method 名。命令内部固定映射到标准 method。命令名避免使用三字母缩写，降低和系统命令、shell alias、包管理器工具冲突的概率。

### 2.2 通用参数

所有命令支持以下通用参数：

```text
--model <alias>              逻辑模型名或精确模型名，默认由命令决定
--profile <balanced|fast|quality>
--max-cost <usd>
--max-latency-ms <ms>
--no-fallback
--idempotency-key <key>
--trace-id <trace_id>
--json                       输出完整 typed response JSON 到 stdout
--timeout <seconds>          当前 CLI 进程最长等待时间
```

`--profile` 映射到 `RoutePolicy.profile`：

| CLI value | AICC value | 语义 |
|---|---|---|
| `fast` | `fast` | 延迟优先 |
| `balanced` | `balanced` | 综合排序 |
| `quality` | `quality` | 质量优先 |

`cost_first` / `cheap` 已删除。`profile` 只在管理员没有锁定时生效，请求策略只能收紧管理员的配置（[aicc_router.md §12.3](aicc_router.md#12-控制面设计)）。

`--no-fallback` 关闭本次请求所用用途的“不可用时”策略：选中的模型失败就返回真实错误，不换模型。用途本来就是 `none` 时没有区别；精确模型请求从不换模型（[aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)）。等价于下面的 policy：

```json
{
  "policy": {
    "no_fallback": true
  }
}
```

### 2.3 输入资源

本地输入文件优先写成 BuckyOS `FileObject`，再以 `ResourceRef::NamedObject` 传给 AICC：

```json
{
  "kind": "named_object",
  "obj_id": "chunk:source-image"
}
```

实现允许在小文件或调试模式下使用 `ResourceRef::Base64`，但 CLI 对外不暴露协议差异。

`obj://bucket/<bucket_id>/<key>`（例如上一条命令返回的 `detail.files[].url`）先经 `bucket.get` 解析为它绑定的 ObjId，再以 `ResourceRef::NamedObject` 传给 AICC。

URL 输入通过 `--url` 或参数值的 URL scheme 识别，转换为：

```json
{
  "kind": "url",
  "url": "https://example.com/image.png",
  "mime_hint": "image/png"
}
```

### 2.4 输出

默认行为：

1. 媒体命令的每个结果都交到运行它的 Agent 的 `artifacts` 桶（`user/<agent app>/<owner>/artifacts`，`documents` 档）：AICC 已绑定进它的 `outputs` 桶（`user/aicc/<owner>/outputs`，7 天，见 [aicc_api设计.md](aicc_api设计.md) §3.1）的结果用 `bucket.copy` 复制过来（按 `extra.materialized_artifacts[].bucket_ref`），不再传字节；URL / base64 / raw PCM 结果读出后上传一次（≤32 MiB `PUT /bucket/v1`，更大走 NDM 上传 + `bind`）。key 为 `<16 位内容摘要>/<文件名>`。结果 `detail.files[] = {url, obj_id, path, bytes, mime, source_kind}`，`url` 是 `obj://bucket/...`，Agent 直接把它列进报告的 artifacts。
2. 输出路径是可选的位置参数：给了才另写一份本地文件（本地工具需要路径时的降级），没有扩展名时按结果类型补上；多结果命令按 `<name>-<n>.<ext>` 写。之后要本地文件用 `materialize_resource obj://bucket/... <path>`。
3. 结构化结果写 JSON 文件；如果未指定输出文件，则写 stdout。
4. `--json` 时不做精简输出，直接输出完整 canonical typed response。

本地输出文件不存在时创建，存在时覆盖。CLI 不做交互确认，因为这些工具面向 Agent 自动化。

Provider 返回的 `ResourceRef::Url` 可能要求 Provider credential，CLI 不直接匿名下载这类
URL。CLI 先将 URL 交给 `POST /kapi/aicc/artifact/open`；AICC 只对已登记且属于当前 tenant
的 URL 返回流，由原 ProviderInstance 的 Adapter 完成读取。仅当 AICC 明确返回 `404`
（URL 未登记）时，CLI 才把它视为普通公开 URL 直接下载；鉴权失败和 Provider 下载失败不得
绕过 AICC 重试。该读取接口只需要 URL 和可选 `artifact_id`，不需要 `task_id`。

异步任务返回 `running` 后，CLI 每 5 秒向 stderr 写一行结构化进度心跳：前缀为
`__BUCKYOS_AGENT_PROGRESS__`，后面紧跟 JSON，包含协议版本、AICC method、stage、task_id
和 elapsed_ms。stdout 仍只写最终 `AgentToolResult`。其中 `task_id` 是 TaskMgr 2.0 的正式
任务 ID，CLI 通过 `get_task({ task_id })` 直接读取 `phase / outcome / result / error`，不通过
`list_tasks` 或 AICC external id 反查。OpenDAN 消费心跳后更新会话状态，并在
默认超时之外继续等待活跃任务；无心跳的普通命令仍使用原有超时规则。

### 2.5 退出码

| code | 含义 |
|---|---|
| `0` | 成功 |
| `1` | 参数错误 |
| `2` | AICC 调用失败 |
| `3` | Provider / route 失败 |
| `4` | CLI 进程等待超时或被外部结束 |
| `5` | 输入 / 输出文件处理失败 |

错误信息写 stderr。`--json` 下错误也应输出结构化 JSON，便于 Agent 解析。

---

## 3. Image CLI

### 3.1 `gen_image`

文生图。调用 `helper.text_to_image`，默认逻辑模型为 `image.txt2img`。

```bash
gen_image "A precise product photo of a matte black desk lamp." result.png
```

参数：

```text
gen_image <prompt> [output_image]
  --negative <text>
  --n <count>
  --aspect <W:H>
  --size <WxH|2K|auto>
  --quality <level>
  --seed <int>
  --format <png|jpg|webp>
```

`--aspect`、`--size`、`--quality` 不在本地枚举：写法由 AICC 在契约入口规整和校验，取值由所选模型决定（[`aicc_api设计.md`](aicc_api设计.md) §8.0）。本地只检查 `--n` 是正整数、`--seed` 是非负整数。

AICC mapping：

```text
method: helper.text_to_image
logical_model default: image.txt2img
params:
  prompt
  negative_prompt
  n
  aspect_ratio
  size
  quality
  seed
  output.media_type
```

示例：

```bash
gen_image "logo mark for a distributed personal cloud OS" logo.png \
  --aspect 1:1 \
  --quality high \
  --profile quality
```

### 3.2 `edit_image`

图生图。映射到 `image.img2img`。

```bash
edit_image source.png "Change the background to a sunny beach." result.png
```

参数：

```text
edit_image <input_image> <prompt> [output_image]
  --strength <0.0-1.0>
  --format <png|jpg|webp>
```

### 3.3 `inpaint_image`

局部重绘。映射到 `image.inpaint`。

```bash
inpaint_image image.png mask.png "Add a vase of flowers on the table." result.png
```

参数：

```text
inpaint_image <input_image> <mask_image> <prompt> [output_image]
  --mask-semantics <white_area_is_edit_area|black_area_is_edit_area|alpha_zero_is_edit_area>
  --format <png|jpg|webp>
```

### 3.4 `upscale_image`

图片超分。映射到 `image.upscale`。

```bash
upscale_image source.png result.png --scale 4
```

参数：

```text
upscale_image <input_image> [output_image]
  --scale <2|4>
  --target-width <px>
  --target-height <px>
  --preserve-faces
  --format <png|jpg|webp>
```

### 3.5 `remove_bg`

图片抠图。映射到 `image.bg_remove`。

```bash
remove_bg product.jpg product_rgba.png
```

参数：

```text
remove_bg <input_image> [output_image]
  --mode <rgba_image|mask>
```

---

## 4. Vision CLI

### 4.1 `ocr_image`

图片 / PDF 页面 OCR。映射到 `vision.ocr`。

```bash
ocr_image page.png result.txt
```

参数：

```text
ocr_image <document> [output_text]
  --level <page|block|line|word>
  --lang <zh,en,...>
  --layout
  --artifact <plain_text|alto_json>
  --json-output <output_json>
```

默认只输出纯文本。`--layout` 或 `--json-output` 会保存结构化 OCR 结果。

### 4.2 `caption_image`

图片描述。映射到 `vision.caption`。

```bash
caption_image image.png
caption_image image.png caption.txt --style short --lang zh-CN
```

参数：

```text
caption_image <image> [output_text]
  --style <short|dense|alt_text>
  --lang <language_tag>
  --n <count>
```

### 4.3 `detect_image`

目标检测。映射到 `vision.detect`。

```bash
detect_image street.png detections.json --classes person,car --threshold 0.3
```

参数：

```text
detect_image <image> <output_json>
  --classes <class1,class2,...>
  --threshold <float>
  --bbox-format <xywh>
  --bbox-unit <px|relative>
```

### 4.4 `segment_image`

图片分割。映射到 `vision.segment`。

```bash
segment_image image.png masks.json --box 120,80,300,600
```

参数：

```text
segment_image <image> <output_json>
  --box <x,y,width,height>
  --point <x,y>
  --text <prompt>
  --mask-format <rle|polygon>
  --bitmap-dir <dir>
```

---

## 5. Audio CLI

### 5.1 `text_to_speech`

文本转语音。映射到 `audio.tts`。

```bash
text_to_speech "你好，欢迎使用 AICC。" result.mp3
```

参数：

```text
text_to_speech <text> [output_audio]
  --lang <language_tag>
  --voice-ref <vref_...>
  --gender <male|female|neutral>
  --style <AICC voice style>
  --instructions <text>
  --speed <float>
  --format <mp3|wav|ogg>
  --sample-rate <hz>
```

CLI 只构造 Provider/Model 无关的 `VoiceSpec`，不接受 Provider 原生 voice ID，也不在 voice 数据中混入路由匹配策略。

`--voice-ref` 用 `audio.voice.create` 注册的个人音色朗读，不能与 `--gender` 同用。此时 CLI 把整个 `voice` 作为 `requirements.canonical_fields["/voice"]` 交给 `route.resolve`，AICC 据此把路由钉到该音色所在的模型和设备；绑定的设备不可用时直接失败，不会改用预置音色或云服务。

### 5.2 `speech_to_text`

语音识别。映射到 `audio.asr`。

```bash
speech_to_text meeting.mp3 transcript.txt --lang zh-CN
```

参数：

```text
speech_to_text <input_audio> [output_text]
  --lang <language_tag>
  --timestamps <none|segment|word>
  --diarization
  --format <txt|json|vtt|srt>
  --artifact-dir <dir>
```

`--format txt` 写 transcript。`json`、`vtt`、`srt` 对应 AICC `output_formats`。

该命令适用于转写明确的语音；音效、音乐或噪声的描述应使用媒体理解。Provider 将低可信候选保留为诊断信息，CLI 的 transcript 正文保持为空。

### 5.3 `gen_music`

音乐生成。映射到 `audio.music`。

```bash
gen_music "A 30-second cheerful acoustic folk song with guitar." result.mp3
```

参数：

```text
gen_music <prompt> [output_audio]
  --duration <seconds>
  --instrumental
  --lyrics <text_or_file>
  --seed <int>
  --format <mp3|wav|ogg>
```

音乐生成命令默认阻塞到音频产物生成完成。中途停止由调用方直接结束 CLI 进程处理。

### 5.4 `enhance_audio`

音频增强。映射到 `audio.enhance`。

```bash
enhance_audio noisy.wav clean.wav --task denoise
```

参数：

```text
enhance_audio <input_audio> [output_audio]
  --task <denoise|dereverb|separate_voice|normalize>
  --strength <0.0-1.0>
  --return-stems
  --stems-dir <dir>
```

---

## 6. Video CLI

视频类命令默认阻塞到视频产物生成完成。中途停止由调用方直接结束 CLI 进程处理。

### 6.1 `gen_video`

视频生成。映射到 `video.generate`；`--model` 为逻辑模型（默认 `video.generate`）时走 `helper.video_generate`。协议见 [video_generation.md](video_generation.md)。

```bash
gen_video "A cinematic tracking shot through a lantern-lit market at dusk." result.mp4
gen_video "Slow push-in; the lamp turns on at the end." result.mp4 --first-frame start.png --last-frame end.png
gen_video "@{hero} runs through the rain toward @{door}." result.mp4 --ref-image hero=hero.png --ref-image door=door.png --duration 6 --aspect 16:9
```

参数：

```text
gen_video <prompt> [output_video]
  --first-frame <image>            # keyframe start（id "first"）
  --last-frame <image>             # keyframe end（id "last"）
  --ref-image <id>=<image>         # reference_image，可重复
  --ref-video <id>=<video>         # reference_video，可重复
  --ref-audio <id>=<audio>         # reference_audio，可重复
  --with-audio <id>                # 该 reference_video 的 include_audio=true
  --clip <id>=<start>-<end>        # reference_video / reference_audio 的 time_range（秒）
  --duration <seconds>
  --aspect <W:H>
  --short-edge <px> | --size <WxH>
  --fps <n>
  --audio <auto|generate|none>
  --format <mp4|webm|mov>
  --negative <text>
  --seed <int>
```

文本、首尾帧和参考图/视频/音频都是同一请求的 `conditions[]`；素材可以是本地路径、http(s) URL 或 `named_object:<obj_id>`。提示词用 `@{id}` 引用素材（`@@` 表示字面量 `@`），条件足以说明时 prompt 可以为 `""`。输出参数组成 `output`。逻辑模型由 AICC 实测素材后选模。所选模型不支持的条件或输出规格返回 `unsupported_operation`，不丢弃、不取近似值；AICC 尚不裁剪素材，`--clip` 只接受覆盖整段素材的区间。

### 6.2 `edit_video`

视频编辑。映射到 `video.edit`，只有具备真实源视频编辑合同的模型可用。要以参考片段生成新视频，使用 `gen_video --ref-video`。

```bash
edit_video source.mp4 "Shift the color palette to teal and warm backlight." result.mp4
```

参数：

```text
edit_video <input_video> <prompt> [output_video]
  --duration <seconds>
  --aspect <W:H>
  --short-edge <px> | --size <WxH>
  --fps <n>
  --audio <auto|generate|none>
  --format <mp4|webm|mov>
```

### 6.3 视频结果

视频类命令从 typed response 的 `videos[]` 取产物，结果多于一个视频时报错，不截断。`detail.video` 带 Provider 声明值（`provider_metadata`）、AICC 实测值（`measured_metadata`）和与请求不一致的 `deviations`。

### 6.4 `extend_video`

视频续写。映射到 `video.extend`。

```bash
extend_video previous.mp4 "Continue the shot over the rooftops." result.mp4 --continuation-handle <provider_handle>
```

参数：

```text
extend_video <input_video> <prompt> [output_video]
  --continuation-handle <provider_handle>  # required; from a compatible previous generation
  --duration <seconds>
  --resolution <720p|1080p|4k>
```

### 6.5 `upscale_video`

视频超分。映射到 `video.upscale`。

```bash
upscale_video source.mp4 result.mp4 --target-resolution 4k
```

参数：

```text
upscale_video <input_video> [output_video]
  --target-resolution <1080p|4k>
  --denoise
  --sharpen <0.0-1.0>
  --fps <int>
```

---

## 7. Service CLI

### 7.1 `ai_provider`

Provider 查询。

```bash
ai_provider list
ai_provider health <exact_model>
```

映射到：

| command | AICC method |
|---|---|
| `ai_provider list` | `provider.list` |
| `ai_provider health <exact_model>` | `provider.health` |

### 7.2 `ai_quota`

AI 用量状态：调用者的 AI Credit 余额（十进制字符串，可以为负）和作用于本人（加 `--app` 时含经该 App / Agent 的调用）的全部时间窗口 limit：周期（5h / 24h / 7d）、单位（credit / token）、上限、已用、状态与 `reset_at_ms`（当前窗口结束时刻；没有活动窗口时缺省，窗口从下一次使用起算）。协议见 [aicc_user_policy.md](aicc_user_policy.md)。

```bash
ai_quota
ai_quota --app aiworkspace
```

映射到 `policy.status`（`{ app_id? }`）。各 AIGC 命令遇到用户策略拒绝时，结果的 `detail.error_code` 为 `quota_exhausted`（limit 用满）/ `credit_insufficient`（Credit 余额用完，不是 Provider 账户余额）/ `quota_unavailable` / `resource_not_permitted`（不可见，或未定价：`details.reason = "unpriced"`）/ `attribution_unavailable`，`detail.details` 为 AICC 的拒绝详情。

### 7.3 `materialize_resource`

将非本地资源保存为当前 workspace 中的本地文件，供 ffmpeg 等本地命令继续处理（工具需要路径时的显式降级；交付和传给下一条命令用 `obj://bucket/...` 或对象 id）。

```bash
materialize_resource 'obj://bucket/user/<agent>/<owner>/artifacts/<key>' inputs/clip.mp4
materialize_resource 'named_object:cyfile:...' inputs/audio.mp3
materialize_resource 'https://example.com/input.wav' inputs/audio.wav --mime audio/wav
```

参数：

```text
materialize_resource <resource> <output_path>
  --mime <mime_type>
```

支持 `obj://bucket/<bucket_id>/<key>`（经 `/bucket/v1` 数据面读取）、`named_object:<typed_object_id>`、直接的 `cyfile:` / `chunk:` typed ID、HTTP(S) URL
和 data URL。命令保留完整 typed object ID，目标文件已存在时拒绝覆盖。它不创建 AICC
推理任务，只复用 SDK 的 ResourceRef 读取能力。

---

## 8. 命令到 AICC Method 映射

| CLI | AICC method | capability | 默认 logical_model |
|---|---|---|---|
| `gen_image` | `helper.text_to_image` | `image` | `image.txt2img` |
| `edit_image` | `image.img2img` | `image` | `image.img2img` |
| `inpaint_image` | `image.inpaint` | `image` | `image.inpaint` |
| `upscale_image` | `image.upscale` | `image` | `image.upscale` |
| `remove_bg` | `image.bg_remove` | `image` | `image.bg_remove` |
| `ocr_image` | `vision.ocr` | `vision` | `vision.ocr` |
| `caption_image` | `vision.caption` | `vision` | `vision.caption` |
| `detect_image` | `vision.detect` | `vision` | `vision.detect` |
| `segment_image` | `vision.segment` | `vision` | `vision.segment` |
| `text_to_speech` | `audio.tts` | `audio` | `audio.tts` |
| `speech_to_text` | `audio.asr` | `audio` | `audio.asr` |
| `gen_music` | `audio.music` | `audio` | `audio.music` |
| `enhance_audio` | `audio.enhance` | `audio` | `audio.enhance` |
| `gen_video` | `helper.video_generate`（精确模型时 `video.generate`） | `video` | `video.generate` |
| `edit_video` | `video.edit` | `video` | `video.edit` |
| `extend_video` | `video.extend` | `video` | `video.extend` |
| `upscale_video` | `video.upscale` | `video` | `video.upscale` |

---

## 9. Request 构造示例

`gen_image "prompt" result.png --aspect 1:1 --quality high` 构造的 AICC request：

```json
{
  "method": "helper.text_to_image",
  "params": {
    "logical_model": "image.txt2img",
    "requirements": {},
    "disable": {},
    "trace_id": "<trace_id>",
    "prompt": "prompt",
    "n": 1,
    "aspect_ratio": "1:1",
    "quality": "high",
    "output": {
      "media_type": "image/png"
    },
    "policy": {
      "profile": "balanced"
    }
  }
}
```

同步成功后，CLI 从 typed response 的 `images[0]` 取生成图片并写入 `result.png`。异步成功时从 TaskMgr 2.0 `result.result.output.artifacts` 读取产物。

---

## 10. 实现建议

### 10.1 安装位置

这些命令应作为 `buckyos-agent tools` 的一部分，打入 OpenDAN / Jarvis 运行环境。建议实现为一个真实 binary 加多个命令别名：

```text
aicc-tool gen_image ...
aicc-tool ocr_image ...

gen_image -> aicc-tool gen_image
ocr_image -> aicc-tool ocr_image
```

这样 Agent 能使用短命令，人类维护时也只有一个入口。

### 10.2 默认连接信息

CLI 默认连接本机 NodeGateway：

```text
http://127.0.0.1:3180/kapi/aicc
```

OpenDAN 使用 AppClient session token 并通过宿主机 NodeGateway 访问服务；本地模式使用 SDK 的标准登录流程。相关环境变量：

```text
BUCKYOS_APPCLIENT_SESSION_TOKEN
BUCKYOS_HOST_GATEWAY
BUCKYOS_NODE_GATEWAY_PORT
AICC_DEFAULT_PROFILE
AICC_DEFAULT_TIMEOUT  # milliseconds; default 900000
```

### 10.3 JSON 输出契约

所有命令在 `--json` 下应至少包含：

```json
{
  "ok": true,
  "method": "helper.text_to_image",
  "task_id": "aicc-001",
  "status": "succeeded",
  "outputs": [
    {
      "path": "result.png",
      "mime": "image/png"
    }
  ],
  "response": {}
}
```

失败时：

```json
{
  "ok": false,
  "method": "helper.text_to_image",
  "error": {
    "code": "route_failed",
    "message": "no provider available"
  }
}
```

### 10.4 MVP 范围

第一批建议只实现：

1. `gen_image`
2. `edit_image`
3. `upscale_image`
4. `remove_bg`
5. `ocr_image`
6. `caption_image`
7. `text_to_speech`
8. `speech_to_text`
9. `gen_video`

这批命令覆盖 Agent 最常用的多模态工具调用场景，同时避开原始 LLM 推理命令。

---

## 11. 非目标

1. 不设计新的 REST AI API。
2. 不在 CLI 中实现 Provider 专有参数透传。
3. 不实现 `chat`、`completion`、`ask`、`reason` 等原始 LLM 推理命令。
4. 不在 CLI 内做复杂模型选择逻辑；路由决策属于 AICC。
5. 不为每个 Provider 设计独立命令。
6. 不暴露 embedding、rerank 等主要面向内部检索链路的中间结果命令。
7. 不暴露 `ai_task` 这类任务管理命令；CLI 默认阻塞到产物完成，中途停止直接结束进程。
