# 媒体理解入口定义 `media.understand`

日期：2026-12-05。来源：[llm_understand_media 升级 TODO](../../notepads/llm-understand-media-upgrade-todo.md) U5、U6、U7（§3.2 的输入输出约定）。

`llm_understand_media`（Agent 内核的工具）把一个输入交给模型之前，先判断能不能直接给；不能直接给的，交给 workflow 的一条**入口定义**，拿回一个模型能收的文件，或者一个文件夹。系统自带的入口是只读的系统定义 `media.understand`（`src/kernel/workflow/defs/media.understand.json`）。企业可以换成自己的定义（§7），只要守本文的输入输出约定。

它取代了原来的 `media.image`、`media.pdf`、`media.video`、`media.document` 四条系统定义（步骤都并进来了；DSL 不能在定义里调另一条定义）。`media.page` 不变。

## 1. 输入

`create_run` 的 `input`，按 `trigger.input_schema` 补默认值并校验，`additionalProperties: false`（旧参数如 `dpi`、`limits` 会得到 `invalid_input`）：

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `obj_id` | string，必填 | — | 输入的 FileObject。服务用调用者的身份检查读权限，再解析出 `content_id`、`size`、`name` |
| `model` | object，必填 | — | 目标模型的媒体画像，即 `buckyos_api::media_fit::ModelMediaProfile` 的 JSON：`exact_model`（必填）、`capabilities`（如 `vision`、`audio_understand`、`video_understand`、`document`）、`limits`（键见 `media_fit::limit_keys`）、`mime_types`（按 `image` / `audio` / `video` / `document` 分的 MIME 列表，缺一类表示该类不限 MIME）。工作流只拿它做判断，不调用这个模型 |
| `page_range` | 整数数组（≥1），最多 200 项 | `[]` | PDF / Office 的页窗口，`[]` 表示从第 1 页起 |
| `max_pages` | 1–200 | 200 | 一个窗口最多几页 |
| `ocr_lang` | string | `auto` | OCR 语言 |
| `segment_ms` | 15000–600000 | 60000 | 录音、视频按多长切段（转写和抽帧共用） |
| `frames_per_segment` | 1–16 | 4 | 视频每段抽几帧 |

调用者不能指定 `content_id`、`size`（服务端删掉再填）。`name` 总是有：FileObject 没有名字时是空字符串（`media.plan` 再把空名字当作 `input`）。触发输出（`${trigger.output.*}`）就是上表加 `content_id`、`size`、`name`。

## 2. 结果

Run `completed` 时，**恰好一个**以 `result` 开头的节点完成，它的输出就是结果。`get_run_output.output` 只有这一个键：没走的路径没有键（不是 `null`），它们的节点在 `node_states` 里停在 `pending`。

```json
{"kind": "file", "obj_id": "cyfile:…", "mime": "…", "name": "…", "reason": "…",
 "transcript": false, "preprocess": {"original": {…}, "sent": {…}, "actions": ["downscaled"]}}

{"kind": "folder", "manifest_obj_id": "mmanifest:…", "reason": "…"}
```

- `kind: file` 且 `obj_id` 等于输入的 `obj_id`：原样放行（`plan` 按精确探测判断模型能直接收）。
- `name` 的扩展名跟着 `mime` 走：`talk.m4a` 的转写叫 `talk.txt`，`report.docx` 转出的 PDF 叫 `report.pdf`。
- `transcript: true`：这个文件是录音的语音识别文本，每行 `[mm:ss-mm:ss] 文字`（超过一小时是 `[h:mm:ss-…]`），听不到的段是 `(no speech recognized)`。
- `preprocess` 只在改过输入时有：缩图（`original` / `sent` / `actions`）、转码（`actions: ["transcoded"]`）。
- `reason` 是给 Agent 看的一句话：判断依据，经过两次判断的（Office 转 PDF 后再判断）用 `; ` 连起来。
- `get_run_output` 把结果里的对象（文件夹则连同 manifest 列出的每个产物）登记给请求者，之后请求者用自己的令牌读得到（只对系统定义，见 §7）。

**拒绝**：输入收不了时，某个步骤以错误码 `unsupported_media` 失败，`message` 就是原因，Run `failed`，不调用任何模型。系统定义里报这个错的节点是 `refuse`、`refuse_office`（`media.refuse`），`plan`（音视频容器里一条流都没有），`silent_transcript`（录音没有音轨）和 `transcode`（同上）。内核应当在 `node_errors` 里找 `code == "unsupported_media"`，不要只看某一个节点。其它失败（`tools_missing`、`resource_limit`、AICC 的错误）按原样是结构化错误。

**文件夹**（`MediaManifest`）：

| 来源 | `family` | 条目 |
| --- | --- | --- |
| PDF、Office（一个页窗口） | `pdf` / `document` | 与原来相同的 `Page` 条目；Office 的页码属于派生 PDF（`derived_content_id`） |
| 录音 | `audio` | 只有 `Segment`：`where.index` 从 1 起、`time_ms`、`end_ms`；`text_obj_id` 是这一段的转写（`[mm:ss] 文字` 行），`audio_obj_id` 是这一段的音频；听不到是 `NoText` |
| 视频 | `video` | `Segment` 同上，加 `Frame`（`time_ms`、`index`、`image_obj_id`）。没有音轨时只有一个 `Absent` 的 `Segment`（`time_ms: 0`、`end_ms` 为时长） |

**页窗口留在内核。** 文件夹的 `range.total` 大于已处理页数时，内核用同一个模型、下一个 `page_range` 再调一次，用 `MediaManifest::merge_range` 合并。DSL 的 for_each 只能展开一个 Apply，而一个页窗口是四步（文本、页图、OCR、目录），所以窗口循环不写在定义里（U5 允许，记在这里）。

## 3. 路径

`capabilities` → `plan` → 分支 `route`（按 `plan.output.path`）：

| `plan.path` | 什么时候 | 之后的节点 | 结果节点 |
| --- | --- | --- | --- |
| `original` | 模型能直接收（`media_fit::direct_verdict`） | — | `result_original` |
| `fit_image` | 图片超出模型的图片限制，或模型没写图片限制；模型要有 `vision` | `fit_image` | `result_fit_image` |
| `transcode` | 模型能听（`audio_understand`），只是不收这个格式；转成它收的格式（按 `mime_types` 依次试 mp3、m4a、wav、flac，估算的大小也要在限制内） | `transcode` | `result_transcode` |
| `transcribe` | 录音，模型不能听，或转码也放不下 | `split_audio` → 分支 `speech` | 见下 |
| `video_folder` | 视频，模型不能直接收 | `split_audio` → 分支 `speech` | 见下 |
| `pdf_folder` | PDF，模型不能直接收 | `pdf_text` → `pdf_render` → `pdf_ocr` → `pdf_catalog` | `result_pdf_folder` |
| `office` | DOCX、PPTX、ODT、ODP、DOC、PPT、RTF | `to_pdf` → `plan_pdf`（对派生 PDF 再判断一次）→ 分支 `route_pdf`：`original` → `result_office_pdf`；`pdf_folder` → `office_text` → `office_render` → `office_ocr` → `office_catalog` → `result_office_folder`；其它 → `refuse_office` | 同左 |
| `unsupported` | 图片但模型看不见；文字太长；压缩包；表格；认不出的格式 | `refuse` | —（`unsupported_media`） |

语音的两条路径共用前半段。分支 `speech` 按 `split_audio.output.status`：

- `ok` → `asr_route`（`service::aicc.route.resolve`，`audio.asr`）→ for_each `transcribe`（每段一次 `service::aicc.audio.asr`，并发 4）→ `transcript` → 分支 `deliver`（按 `transcript.output.path`）：
  - `file`：转写放得进模型的上下文 → `result_transcript`
  - `folder`：放不下 → `audio_catalog` → `result_audio_folder`
  - `video`：视频 → `frames`（分段抽帧）→ `video_catalog` → `result_video_folder`
- `absent`（没有音轨）→ `silent_transcript` → `silent_frames` → `silent_catalog` → `result_silent_video_folder`。不问 AICC 要语音模型：Zone 没配语音识别时，无声视频照样能做。录音没有音轨时 `silent_transcript` 以 `unsupported_media` 失败。

分支不能汇合，所以每条路径有自己的结果节点；一个节点只能被一个分支节点指向（两个分支都指向它会等不到前驱），所以 Office 那边有自己的 `refuse_office`。

全部节点：`capabilities`、`plan`、`route`、`result_original`、`fit_image`、`result_fit_image`、`transcode`、`result_transcode`、`split_audio`、`speech`、`asr_route`、`transcribe`（for_each，body `asr`）、`transcript`、`deliver`、`result_transcript`、`audio_catalog`、`result_audio_folder`、`frames`、`video_catalog`、`result_video_folder`、`silent_transcript`、`silent_frames`、`silent_catalog`、`result_silent_video_folder`、`pdf_text`、`pdf_render`、`pdf_ocr`、`pdf_catalog`、`result_pdf_folder`、`to_pdf`、`plan_pdf`、`route_pdf`、`result_office_pdf`、`office_text`、`office_render`、`office_ocr`、`office_catalog`、`result_office_folder`、`refuse`、`refuse_office`。36 个步骤里 34 个绑定 Native 函数，`asr_route` 和 `asr` 是 AICC 调用。

## 4. 判断：`media.plan`

`media.plan {content_id, name, model}` 精确探测输入，再用 `media_fit::direct_verdict` 对 `model` 判断。纯函数，可缓存（键含 `name`，因为没有魔数的格式靠扩展名）。

- **认格式靠字节**：读开头 64 KiB 认魔数（图片、PDF、各种音视频容器、压缩包）；zip 不超过 64 MiB 时看里面认 DOCX / PPTX / XLSX / ODF；都不是时才看扩展名和是否像 UTF-8 文字。
- **量尺寸**：图片读宽高（GIF 和常见格式的文件头）；PDF 有 `pdfinfo` 时数页数和页面尺寸，没有时页数未知（模型写了页数限制就不直接给）；音视频用 `ffprobe`（经 `/ndn/` 令牌读，不落临时文件），封面图不算视频流。音视频没有 `ffprobe` 时 `tools_missing`；没有任何流时 `unsupported_media`。
- **规则在 `media_fit`**：模型没写某类的字节上限时按整个请求的 `request.max_input_bytes`（`route.resolve` 带出，在 AICC 保护上限内）判断，两个都没有才不直接给；没写尺寸、时长、页数上限的不挡（只写了图片字节上限时，字节内的图片任意尺寸都直接给）。`plan` 不另立规则，只决定不能直接给之后走哪条路（§3 表）。

输出：`path`、`kind`（`image` / `audio` / `video` / `pdf` / `office` / `text` / `archive` / `other`）、`mime`、`name`、`reason`、`facts`（`MediaFacts` 加 `format`、`has_audio`、`has_video`、编码、页面尺寸）、`fit`（缩图目标：模型写了就用模型的，否则长边 2048、像素 4194304；字节取 `image.max_input_bytes` 和 `request.max_input_bytes` 里小的，都没写时 3.5 MiB）、`transcode`（`{format, mime}`）、`office_format`。

## 5. 新函数

| 函数 | 参数 | 结果 | 说明 |
| --- | --- | --- | --- |
| `media.plan@1` | `content_id`、`name`、`model` | §4 | 工具都是可选的（`ffprobe`、`pdfinfo` 进指纹） |
| `media.split_audio@1` | `content_id`、`segment_ms`（≥5000）、`max_duration_ms` | `status`（`ok` / `absent`）、`duration_ms`、`codec`、`segments[{index, start_ms, end_ms, audio_obj_id, bytes}]`、`asr_items[{audio: {kind: "named_object", obj_id}}]` | 第一条音轨转单声道 16 kHz、48 kbit/s MP3，ffmpeg segment 切段，按段列表的时间戳；去掉元数据、bitexact，同一输入切出同样的对象。最多 1000 段 |
| `media.transcode_audio@1` | `content_id`、`format`（mp3 / m4a / wav / flac）、`max_duration_ms` | `audio_obj_id`、`mime`、`bytes`、`duration_ms` | |
| `media.transcript@1` | `family`（audio / video）、`split`、`asr`（每段一个 AICC 结果，个数要和段数相同）、`model`、`reason` | `status`（`ok` / `no_text` / `absent`）、`path`（`file` / `folder` / `video`）、`reason`、`transcript_obj_id`、`bytes`、`duration_ms`、`segments[{index, start_ms, end_ms, status, text_obj_id?, audio_obj_id?, chars?}]` | 有分句时间的按分句（加上段起点），没有时整段一行。录音的转写用 `direct_verdict`（`text/plain`）判断放不放得进 |
| `media.result@1` | `output`（§2 的结果；`reason` 可以是字符串或字符串数组） | §2 的结果 | 检查约定、补 `name` 的扩展名和 `transcript: false` |
| `media.refuse@1` | `reason` | — | 总是以 `unsupported_media` 失败，`is_pure: false` |

改动的函数：`media.extract_frames` 多了 `strategy: "segmented"`（参数 `segment_ms`、`frames_per_segment`；每段在段内均匀取帧，帧带 `segment`），超时 1800 秒；`media.build_catalog` 的 `family` 多了 `audio`，多了参数 `transcript`（视频、录音的段条目来自它）；`media.probe` 跳过封面图。这几个函数的 revision 升到 `impl-4`，旧缓存不再命中。

执行上限（`ExecutionLimits`）：`max_frames` 从 64 提到 1024（四小时视频按默认每分钟 4 帧是 960 帧）；经 `/ndn/` 流式读的工具输入另有上限 `max_stream_bytes`，默认 16 GiB（整读进内存的仍是 `max_input_bytes`）。

## 6. 逐段转写与时长

- **for_each 的直执行分片**：body 是 `service::` 这类直执行 adapter 时，分片在编排器里、Run 的锁外直接调用，最多 `concurrency` 个同时在途，结果按下标排列。item 是对象时**合并进 body 的输入**（同名字段以 item 为准），不加 `_item` / `_index`，因为 AICC 的请求类型拒绝未知字段；item 不是对象时照旧带 `_item` / `_index`。body 标了 `idempotent: true` 时先查 adapter 步骤缓存（键是 executor 加完整输入，30 天），命中就不调用，`step.progress` 事件的 `source` 是 `cache`；调用成功的结果写进缓存。同一段音频、同一个语音模型不会转写两次。一个分片失败时 for_each 节点失败，`node_errors.<for_each>` 是 `executor_error`，`details.shard` 是下标。
- **`asr_route` 不缓存**（`idempotent: false`）：每次 Run 都问 AICC 现在用哪个语音模型。
- **时长**：系统定义的每个步骤 `max_attempts: 1`、`fallback: abort`；`split_audio`、`frames` 1800 秒，`transcode` 1200 秒，`pdf_ocr` 900 秒，`pdf_render`、`to_pdf` 600 秒，`pdf_text` 300 秒，其余 120 秒；整个 Run `max_duration: 120m`。录音、视频最长 4 小时（`max_duration_ms: 14400000`）。抽帧数是段数乘每段帧数，超过 1024 时 `resource_limit`：`segment_ms` 取最小值 15 秒时，`frames_per_segment` 要相应调小。
- **AICC 的等待**：`audio.asr` 返回 `running` 时 adapter 等任务结束，最长 30 分钟。调用在 Run 的锁外进行（[executor list.md](executor%20list.md)），转写期间照样能读这个 Run、取消它；Run 的 `max_duration` 在每个分片的结果回来时检查。一小时的录音是 60 段，按每段十几秒、并发 4 算是几分钟。

## 7. 企业换入口（U7）

内核跑哪条定义由环境变量 `LLM_UNDERSTAND_MEDIA_WORKFLOW` 决定，不设就是 `media.understand`。企业的定义是用户定义：

- **约定**：输入用 §1 的 `trigger.input_schema`（默认值可以改），结果守 §2：恰好一个 `result*` 节点完成，拒绝用 `unsupported_media`。最简单的做法是复制系统定义再改；`/tool/media.*` 的函数用户定义都能调用。
- **能用什么**：已注册的 Native 函数（`/tool/media.*@1`，不能注册新的 Native 函数）、`service::aicc.*`、人工步骤。用户定义以 workflow 服务的身份执行，函数读得到调用者本来读不到的对象（设计 §10.4 记下的已知风险，owner 暂不处理；入口可替换后影响面变大）。
- **示例**：[`src/kernel/workflow/examples/media.understand.enterprise.json`](../../src/kernel/workflow/examples/media.understand.enterprise.json)（`corp.media.understand`）。`plan` 之后先过分支 `policy`（按 `plan.output.kind`）：录音、视频一律走 `refuse_by_policy`，以 `unsupported_media` 拒绝（“this organization does not send recordings or videos to models”），模型能原样收下的也一样；其余进分支 `audit`（按 `plan.output.path`，和系统定义的分流相同），在结果之前多一步 `keep_*`，把产物（原样放行的就是输入本身）交给 `service::kb.store {objects, folder: "/knowledge/media"}` 另存一份；`max_pages` 默认改成 50。每个请求的审计记录就是它的 Run：`requested_by`、输入、`plan` 的事实和判断、结果都在里面（`list_runs` 按定义列出）。单测：`orchestrator::tests::the_enterprise_example_audits_keeps_and_refuses_by_policy`（编译、绑定、另存、按规定拒绝）和 `server::tests::an_organization_submits_its_own_entry_definition`（提交、运行）。

现在还用不起来的地方（都是 workflow 服务现有的规则，改哪一条要 owner 定）：

1. **另存没有现成的 adapter。** 系统里没有 `service::kb.store`，也没有任何把对象存到指定位置的函数或 adapter；示例里这一步是留给企业换成自己存储的位置，照原样运行会在这一步失败。
2. **只有定义的主人能运行它。** 用户定义只有 owner（`user_id` 和 `app_id` 都相同）或管理员能 `create_run`；管理员提交的定义，Agent 的身份（`<user>/<agent app>`）运行时被拒（`NoPermission`）。
3. **结果不登记给请求者。** `get_run_output` 只对系统定义把结果里的对象登记给请求者（一个用户定义输出了某个对象 id，不能因此读到它）。企业定义转出来的文件或文件夹，请求者读不到；只有原样放行的输入本来就读得到。TODO §3.2 要求“拿回来的文件或文件夹当前调用者读得到”。
4. **变量里写的是记录 id。** 用户定义按 `submit_definition` 返回的 `workflow_id`（`wf-<uuid>`）寻址，不是 DSL 里的 `id`；定义内容一改就是一条新记录、新 id。

2 和 3 可以一起解决：管理员提交时标明这是全 Zone 共用的定义（比如一个标签），这类定义所有人都能运行、结果像系统定义一样登记。代价是 §10.4 的风险直接变成“谁都能借它读到别人的对象”，所以要 owner 定。

## 8. 测试

- `cargo test -p workflow -- --test-threads=1`：判断规则（`functions::media::tests::understand::*`：各类型和限制下的路径、认格式、缩图目标、转码目标）、转写合并与文件 / 文件夹、分段抽帧的时间点、录音和视频的 manifest、结果的形状与拒绝；`orchestrator::tests` 的 for_each 直执行分片（合并 item、第二次全部命中缓存、失败带下标）和 `media.understand` 的转写、视频（有声、无声）、Office、拒绝几条路径；`system_defs::tests`（播种、每个分支覆盖全部取值、只许 `service::aicc.`）；`server::tests` 的原样放行、缩图、拒绝、输入校验。
- 带 `--ignored` 的真实工具用例：`understand::ffmpeg_splits_transcodes_plans_and_samples_by_segment`（本机 ffmpeg 切段、转码、判断、分段抽帧）。
- 真实 Zone：`test/workflow_test` 的 WF-DV-009、011、012、013、014、015、016、018（见 [testcases.md](../../test/workflow_test/testcases.md)）。WF-DV-014 的转写部分要 Zone 的 AICC 有 `audio.asr` 路由，没有时记 Blocked。
