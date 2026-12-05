# AI：AICC、Personal Agent、企业级功能

计划 §8.2 里的 AI-01～AI-06、AI-10～AI-17、AI-40～AI-42。Computer Use、Agent 浏览器、AI 语音在 [ai-ext.md](ai-ext.md)。

脚本部分在 `e2e/specs/ai.spec.ts`，在 Z1 上执行：

```bash
cd test/release_test_plan/e2e
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ai.spec.ts
```

## 执行顺序

AI-01、AI-02 要先于 AI-03 执行，保证用的只有 SN 提供的 AI（计划 §8.2）。在新激活的 Z1 上按下面的顺序做：

1. SMOKE-4（建好 Agent）。
2. 用到 AI 的问答：AI-11.1、AI-01.1～AI-01.4、AI-02.1～AI-02.4、AI-06.x、AI-14.1；人工的 AI-01.3；[journeys.md](journeys.md) 的 J-08.1（视频）；[ai-ext.md](ai-ext.md) 里 AI-50 的语音提问。
3. AI-01.9：统计这一轮带到了哪些必备用途。
4. AI-03～AI-05：添加 Provider、调路由。
5. 其余各项。

脚本文件里的测试已按这个顺序排好，整份跑就行。分开跑时：

```bash
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ai.spec.ts --grep "AI-(0[126]|1[14])\." --grep-invert "AI-01\.9"
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ai.spec.ts --grep "AI-01\.9"
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ai.spec.ts --grep "AI-0[345]\."
```

## Agent 的回答怎么判

Agent 的回答来自真实模型，每次不一样。脚本只判三件事：这一轮正常结束了、有文字回答、带上了预设的事实（例如图中文字的编号）。回答全文、用时、截图都存成证据，回答对不对、好不好由人看（结果记为 REVIEW，计划 §3.2）。人工用例同样按“检查”里写的事实判，不比原文。

“在工作”的样子：发出问题几秒后，Agent 先回一条「收到，开始处理…」，答完后这条被改成回答（带「已编辑」）；处理期间输入框上方显示「Agent 正在处理你的消息。停止后才能发送下一条。」和「停止」按钮；交给后台做的事，回答里有工作卡片，卡片上有状态和用时。几秒内就答完的，可以没有这些。

## 凭据和参数

都写在 `e2e/release.env.json` 的 `extra` 里（不进仓库）：

| 键 | 内容 | 用于 |
| --- | --- | --- |
| `aiProviders.openai`、`.anthropic`、`.google`、`.openrouter` | `{ "apiKey": "…", "model": "可选，Playground 里调用的模型" }` | AI-03.1～AI-03.4 |
| `aiProviders.custom` | `{ "baseUrl": "https://…/v1", "apiKey": "…", "model": "可选" }`，一个 OpenAI 兼容的端点 | AI-03.5 |
| `aiRouteModel` | 可选，AI-05.1 指定给 llm.chat 的模型，形如 `gpt-5.1-mini@openai-rtp…`；不填时脚本挑一个 | AI-05.1 |
| `telegram` | `botToken`、`ownerAccount`、`strangerAccount` | AI-13.1 |

缺哪一家的密钥，对应的用例记 NOT_RUN。问天气的城市用环境变量 `RTP_WEATHER_CITY` 换，格式“英文名/中文名/日文名”，默认 `Tokyo/东京/東京`。

## 提问的语言

用例里「」中的提问照原文发。英文为主；有几条有意用中文、日文（[environment.md](../environment.md) §2.8），例如 AI-01.4 用英文写、让它译成中文、再用日文要摘要。AI-11.1 每个 Zone 都做，按这个 Zone 分到的内容语言问：Z3 中文，Z5 日文，其余英文（`release.env.json` 里 Zone 的 `lang`）。

## S-LLM 样本

路径相对样本根目录（`release.env.json` 的 `samples`）。前面几类是仓库里现成的测试素材，按“来源”复制过来。

| 路径 | 来源 | 内容 |
| --- | --- | --- |
| `S-LLM/image/scene.png` | `test/jarvis_media_dv/assets/image_primary.png` | 粉色花朵、岩石和绿叶 |
| `S-LLM/image/mountain.png` | `test/jarvis_media_dv/assets/image_secondary.png` | 蓝天、山地和盘山公路 |
| `S-LLM/image/text.png` | `test/jarvis_media_dv/assets/image_ocr.png` | 只有一行字 `BUCKYOS-DV-4827` |
| `S-LLM/audio/speech_zh.wav` | `test/jarvis_media_dv/assets/audio_speech.wav` | 中文人声“今天的测试编号是四八二七”（用英文问它） |
| `S-LLM/audio/sfx.wav` | `test/jarvis_media_dv/assets/audio_sfx.wav` | 蜂鸣、敲击和底噪，没有人声 |
| `S-LLM/video/flower.mp4` | `test/jarvis_media_dv/assets/video_fresh.mp4` | 粉色花朵轻轻摆动，4 秒 |
| `S-LLM/video/flower.vtt` | `test/jarvis_media_dv/assets/video_subtitle.vtt` | 字幕，含 `AICC-SUBTITLE-2468` |
| `S-LLM/doc/facts.md` | `test/jarvis_media_dv/assets/document_facts.md` | `AICC-DOC-7319`，负责人 Lin，预算 4827 |
| `S-LLM/doc/facts.html` | `test/aicc_test/fixtures/facts.html` | `AICC-FIXTURE-7319` |
| `S-LLM/doc/facts.xlsx` | `test/aicc_test/fixtures/facts.xlsx` | A1 `AICC-FIXTURE-7319`，B1 4827 |
| `S-LLM/doc/facts.csv` | `test/aicc_test/fixtures/facts.csv` | marker、owner、budget 三列：`AICC-FIXTURE-7319`、Lin、4827 |
| `S-LLM/doc/facts.pdf` | `test/aicc_test/fixtures/facts.pdf` | “AICC-FIXTURE-7319 owner Lin budget 4827” |
| `S-LLM/doc/facts.docx` | `test/aicc_test/fixtures/facts.docx` | 同上 |
| `S-LLM/doc/facts.pptx` | `test/aicc_test/fixtures/facts.pptx` | `AICC-FIXTURE-7319` |
| `S-LLM/doc/facts.epub` | `test/aicc_test/fixtures/facts.epub` | `AICC-FIXTURE-7319` |
| `S-LLM/archive/mixed.zip` | `test/jarvis_media_dv/assets/archive_mixed.zip` | README.txt、docs/中文说明.md（都有 `AICC-ZIP-8642`）、data/items.csv、media/marker.png、空目录 empty |
| `S-LLM/archive/encrypted.zip` | `test/aicc_test/fixtures/zip_encrypted_flag.zip` | 带加密标志的 zip |
| `S-LLM/text/long_article.md` | `doc/system-services.md` | 约 4.5 万个字符的英文长文，讲默认运行的系统服务（AI-01.4 的摘要用） |
| `S-LLM/long/docs-en.pdf` | 生成：把 `doc/`、`sdk/` 下的英文文章按目录、文件名顺序拼起来，用 LibreOffice 转成 PDF | 约 280 页的长 PDF |

长 PDF 的三个问题和应当答出的事实（取自冻结版本的文档；文档改了，跟着改问题）：

| 问题 | 事实 | 出处（2026-12-05 生成的那份里的页码） |
| --- | --- | --- |
| In this document, what license does the first-party code in the BuckyOS repository use? And the related public repositories? | `AGPL-3.0-only`；`Apache-2.0` | doc/licensing.md，第 114 页前后 |
| In the same document, how many service specs does a newly activated Zone have by default, and under which system-config key is each one written? | 13 个；`services/<service name>/spec` | doc/system-services.md，第 152 页前后 |
| In the same document, what are the only two things a skill directory may contain? What happens if a package has a tools/ directory? | `SKILL.md` 和 `references/`；被拒绝，提示改做扩展工具包 | doc/xllm-cmd-skills.md，第 172 页前后 |

文档类样本里，html、xlsx、pdf、docx、pptx、epub 的编号都是同一个 `AICC-FIXTURE-7319`。每个样本在新会话里问，避免上下文串题；Agent 有长期记忆，后问的样本可能凭记忆答出编号，复核时看回答是否说出了这个文件特有的内容（例如 xlsx 的单元格位置）。

---

## AICC

计划 §8.2 的真实任务和用例的对应：

| 真实任务 | 想带到的必备用途 | 用例 |
| --- | --- | --- |
| 和 Agent 聊天、问天气 | chat、swift | AI-11.1、AI-01.1 |
| 请 Agent 联网调研一个问题，给出来源 | research、explore | AI-01.2 |
| 请 Agent 在一批文件里找出某一份 | find | AI-01.3 |
| 请 Agent 写一篇短文，翻译成另一种语言，再给一篇长文做摘要 | write、translate、summarize | AI-01.4 |
| 请 Agent 做计划并写一个网页应用 | plan、code | AI-14.1 |
| 请 Agent 看一张图、读一段音频和一段视频 | vision、media | AI-06.1～AI-06.5 |
| 请 Agent 读出扫描件里的文字，描述一组照片 | vision.ocr、vision.caption | AI-02.1 |
| 用语音提问；请 Agent 把一段文字读出来 | audio.asr、audio.tts | AI-50 的用例（ai-ext.md）、AI-02.2 |
| 请 Agent 画一张配图，再按一张照片改图 | image.txt2img、image.img2img | AI-02.3 |
| 用 AI 短片模板做一段视频 | video.generate | J-08.1（journeys.md）、AI-02.4 |
| 这一轮没有带到的必备用途 | 全部 19 个 | AI-01.9 |

当前实现：AICC 新建的库里没有任何配额策略（`src/frame/aicc/src/storage/mod.rs:400-415` 只建表），而调用准入在没有任何一层策略表态时按“不可见”拒绝（`src/frame/aicc/src/policy/mod.rs:600-625`、`src/frame/aicc/src/service/policy.rs:524-527`）；SN Router 也没有像本地模型那样自动开放（`src/frame/local_models/src/aicc.rs:199-223` 只给本地模型开放）。照代码读，新激活的 Zone 里 Agent 调 SN 的模型可能被拒，Agent 会回「我使用的 AI 模型没有向你开放，或者还没有定价。请管理员在 AI Center › 策略 中开放或定价。」。这只是读代码的推断，没有在真实 Zone 上验证。第一次在新激活的 Z1 上执行时确认：遇到就记 FAIL，附「AI 中心」→「配额策略」页的截图。

### AI-11.1 问今天和明天的天气

- 验证：AI-11、AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 环境：Z1～Z5（SMOKE-4 之外，每个 Zone 用 `--grep "AI-11\.1"` 跑这一条）
- 前置：账号 owner；Agent 已建好（SMOKE-4）；Z1 上还没有做 AI-03

步骤：

1. 打开「MessageHub」，进入和 Agent 的会话，点「会话列表」→「新建会话」，起个名字，「创建」。
2. 按这个 Zone 的内容语言发：英文「What's the weather in Tokyo today and tomorrow?」；Z3 发中文「东京今天和明天的天气怎么样？」；Z5 发日文「東京の今日と明日の天気を教えてください。」。
3. 等它回答完。

检查：

- 回答与所问的地点、日期相符：说的是东京，今天和明天分开说，用的是提问的语言；对照一个公开天气网站当时的预报，大致一致（人看）。
- 回答过程中看得到它在工作（见上文“在工作”的样子）。几秒内答完的可以没有，看计时。
- AI-01：用的是 SN 提供的 AI，由 AI-01.9 统一看。

证据：问答全文、执行时的日期和时区、从发出到回答完的用时、截图。

### AI-01.1 闲聊几轮、快问快答

- 验证：AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；还没有做 AI-03

步骤：

1. 在和 Agent 的会话里「新建会话」。
2. 发「I want to cook a simple dinner at home this weekend. Suggest three easy home-style dishes, one sentence each.」，等回答。
3. 接着发「What ingredients do I need for the second dish?」，等回答。
4. 发「Answer in one sentence: how many meters are in a kilometer?」，等回答。

检查：

- 任务办成：三次都回答了；第二次说的是第一次推荐里的第二道菜（记得上文）。
- 第四问答 1000 米，几秒内答完。
- 用的是 SN 提供的 AI：见 AI-01.9。

证据：三次问答全文和各自的用时；截图。

### AI-01.2 联网调研一个问题，给出来源

- 验证：AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-01.1

步骤：

1. 「新建会话」，发「Search the web for the latest stable version of the Rust programming language and its release date. Include links to the sources you found.」。
2. 等它回答完（交给后台做时，等工作卡片都结束）。

检查：

- 任务办成：回答里有版本号和日期，有至少一个来源链接。
- 版本号、日期与来源页面一致，链接能打开、确实是出处（对照 https://blog.rust-lang.org/releases/ ）。
- 用的是 SN 提供的 AI：见 AI-01.9。

证据：问答全文（含链接）、用时、截图。

### AI-01.3 在一个文件夹里找出某一份文件

- 验证：AI-01
- 方式：人工
- 前置：同 AI-01.1；S-STORY 的项目文件夹（需求 Word、报价表、会议纪要）

步骤：

1. 打开「文件」，把 S-STORY 的项目文件夹上传到 home 下。
2. 在和 Agent 的会话里「新建会话」，点输入框旁的「选择文件夹」，在选择器里选这个文件夹。
3. 发「Which file in this folder is the quotation? Tell me its file name and the quoted total.」，等回答。

检查：

- 任务办成：指出的文件就是报价表，文件名和总额与原件一致。
- 没有把别的文件当成报价表，也没有编造文件名。
- 用的是 SN 提供的 AI：见 AI-01.9。

证据：问答截图；报价表里总额那一处的截图。

### AI-01.4 写短文、翻译、给长文做摘要

- 验证：AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-01.1；样本 `S-LLM/text/long_article.md`

步骤：

英文写，中文翻，日文摘要：

1. 「新建会话」，发「Write a short piece of about 200 words on the essentials of growing mint on a balcony.」，等回答。
2. 发「把上面这篇短文翻译成中文。」，等回答。
3. 点「添加附件」→「从当前设备选择文件」，选 `long_article.md`，发「添付の長い記事を、日本語で200字以内に要約してください。」，等回答。

检查：

- 任务办成：短文切题，长度在 200 词上下；译文是中文，意思与短文一致；摘要是日文，远短于原文，讲到了原文的主题（默认运行的系统服务各做什么），没有编造。
- 用的是 SN 提供的 AI：见 AI-01.9。

证据：三次问答全文和用时；截图。

### AI-02.1 读出扫描件里的文字，描述一组照片

- 验证：AI-02
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-01.1；样本 `S-LLM/image/text.png`、`scene.png`、`mountain.png`

步骤：

1. 「新建会话」，附上 `text.png`，发「This is a scanned page. Read out the text on it exactly as written.」，等回答。
2. 附上 `scene.png` 和 `mountain.png`，发「Describe these two photos in one sentence each.」，等回答。

检查：

- 任务办成：读出 `BUCKYOS-DV-4827`，一字不差；两张照片的描述各自对得上（花朵、岩石、绿叶；蓝天、山地、盘山公路）。
- 用的是 SN 提供的 AI：见 AI-01.9。

证据：问答全文、截图。

### AI-02.2 听一段录音回答问题，把一段文字读出来

- 验证：AI-02
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-01.1；样本 `S-LLM/audio/speech_zh.wav`

步骤：

1. 「新建会话」，附上 `speech_zh.wav`（中文录音），发「Listen to this recording: what test number does it say?」，等回答。
2. 发「Read this aloud and send me the audio: "Today's meeting has moved to 3 p.m. Please be on time."」，等回答和音频附件出现。
3. 播放回答里的音频。

检查：

- 任务办成：第一问答 4827；第二问回答里带一段音频，读的是这句英文，听得清。
- “用语音提问”（按住说话发语音）在 AI-50 的用例里做，那里带到 audio.asr。
- 用的是 SN 提供的 AI：见 AI-01.9。

证据：问答全文；音频附件的截图；音频文件（在消息里「保存」下来）。

### AI-02.3 画一张配图，再按一张照片改图

- 验证：AI-02
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-01.1；样本 `S-LLM/image/scene.png`

步骤：

1. 「新建会话」，发日文「挿絵を1枚描いてください：早朝の湖のほとりで、白鷺が一羽、浅瀬に立っている。水彩画風で。」（清晨的湖边，一只白鹭站在浅水里，水彩风格），等图片出现。
2. 附上 `scene.png`，发「Turn this photo into a snowy winter scene, keeping the original composition.」，等图片出现。

检查：

- 任务办成：第一张图符合描述（湖边、白鹭、水彩）；第二张保留了原图的花和岩石的构图，换成了雪景。
- 用的是 SN 提供的 AI：见 AI-01.9。

证据：两张图的截图（或「保存」下来的文件）；用时。

### AI-02.4 在聊天里用一张照片生成短视频

- 验证：AI-02
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-01.1；样本 `S-LLM/image/scene.png`

主路径“用 AI 短片模板做一段视频”是 [journeys.md](journeys.md) 的 J-08.1，它也给 AI-02 作证。这一条是聊天里的同一种能力，在 J-08.1 之外再带一次 video.generate。

步骤：

1. 「新建会话」，附上 `scene.png`，发「Use this photo to make a short video of about 4 seconds, with the flower swaying gently in the breeze.」。
2. 等视频附件出现（可能要十几分钟）。

检查：

- 任务办成：回答里带一段视频，能播放，画面是这张照片里的花，有轻微摆动。
- 视频服务不可用时，Agent 说明了原因，而不是一直不回或报一串代码。
- 用的是 SN 提供的 AI：见 AI-01.9。

证据：视频附件截图、视频文件、用时。

### AI-01.9 记录这一轮带到的必备用途

- 验证：AI-01、AI-02
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；上面 AI-01、AI-02 的用例，AI-06.x、AI-14.1、J-08.1、AI-50 的用例都做完；还没有做 AI-03

步骤：

1. 打开「AI 中心」→「提供商」，看列表。
2. 点「路由管理」，「显示」选「必备（N）」，记下每张用途卡片（卡片上标着「必备用途」）。
3. 点「用量」→「路由 Trace 审计」。在搜索框里逐个输入必备用途的名字（例如 `llm.chat`），等「筛选」按钮上的数字稳定，记下来。

检查：

- 用的是 SN 提供的 AI：「提供商」里只有标着「系统托管」的 SN Router，没有自己加的 Provider。
- 每个必备用途的调用数：为 0 的就是这一轮没有带到的，列进报告（计划 §8.2）。必备用途的个数与计划写的 19 个不同时，也在报告里说明。
- AI-01、AI-02 的每个任务都办成了：看上面各用例的结论。

证据：Provider 列表截图；必备用途截图；每个用途的调用数表；没有带到的清单。

当前实现：「用量明细」没有用途这一列，也不能按用途筛选（`src/frame/desktop/src/app/ai-center/components/home/UsageDashboard.tsx:937-995`），只能在「路由 Trace 审计」里按名字搜；搜索是包含匹配，数字是“请求里带这个名字的调用”。Agent 的调用记在主人名下（`src/frame/aicc/src/service/identity.rs:495-509`），所以主人看得到。

### AI-03.1 添加 OpenAI

- 验证：AI-03
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；AI-01.9 已做完；`extra.aiProviders.openai.apiKey`（设了消费上限的 Key）

步骤：

1. 打开「AI 中心」→「提供商」→「添加 Provider」。
2. 「选择类型」选 OpenAI，「下一步」。
3. 「连接配置」：实例名填 `openai-rtp…`（脚本用带标记的名字），填 API Key，「下一步」。
4. 「验证」：等它检查完。「下一步」。
5. 「用途覆盖」：看「新覆盖的用途」和「模型变化」，「下一步」。
6. 「确认」：在「哪些人可以使用此 Provider」里，没有跟随全部 Provider 的用户类型时勾「向 管理员 开放（全部模型，跟随清单）」；勾「对所有能使用它的人免费」（自己的 Key，费用直接付给 OpenAI；不勾时模型没有价格会被拒，见 AI-40）。点「创建 Provider」，再点「完成」。
7. 「测试台」：「精确模型」选这个 Provider 的一个便宜的模型，在消息里写「Reply with one word: pong」，「发起调用」。
8. 「用量」→「用量明细」，找这次调用。

检查：

- 填入密钥后列出模型：「验证」一步显示「认证有效」和「已发现 N 个模型」，N 大于 0。
- 界面说明新覆盖了哪些用途：「用途覆盖」一步列出了「新覆盖的用途」（人看截图）。
- 用它的模型完成一次调用：「调用结果」是「调用成功」。
- 用量里看得到：「用量明细」里有一行，提供商是这个实例，精确模型是刚才选的。

证据：向导每一步的截图；发现的模型数；新覆盖的用途清单；调用结果；用量明细截图。

### AI-03.2 添加 Anthropic

- 验证：AI-03
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-03.1；`extra.aiProviders.anthropic.apiKey`

步骤和检查同 AI-03.1，「选择类型」选 Anthropic Claude。

证据：同 AI-03.1。

### AI-03.3 添加 Google Gemini

- 验证：AI-03
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-03.1；`extra.aiProviders.google.apiKey`

步骤和检查同 AI-03.1，「选择类型」选 Google Gemini。

证据：同 AI-03.1。

### AI-03.4 添加 OpenRouter

- 验证：AI-03
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-03.1；`extra.aiProviders.openrouter.apiKey`

步骤和检查同 AI-03.1，「选择类型」选 OpenRouter。

证据：同 AI-03.1。

### AI-03.5 添加 OpenAI 兼容的自定义端点

- 验证：AI-03
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：同 AI-03.1；`extra.aiProviders.custom` 的 `baseUrl` 和 `apiKey`

步骤：

1. 「添加 Provider」，「选择类型」在“其他”里选「自定义 Provider」，「下一步」。
2. 实例名、API Key、Base URL 填好，点「探测端点」，等它列出探到的协议；有需要确认的，勾上确认。「下一步」。
3. 之后同 AI-03.1 的第 4～8 步。

检查：同 AI-03.1；另外，探测结果里认出了 OpenAI 兼容的协议。

证据：同 AI-03.1，加探测结果的截图。

### AI-04.1 填错密钥

- 验证：AI-04
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner

步骤：

1. 「添加 Provider」，选 OpenAI，填一个错的 Key（例如 `sk-rtp-invalid-000…`），「下一步」。
2. 看「验证」一步的提示，不创建，点侧栏的「提供商」离开。
3. 回 MessageHub 问 Agent「一句话回答：一年有几个月？」。

检查：

- 提示能让人分清是密钥错了：显示「认证失败」和原因，「下一步」换成了「返回修改」（人看说法是否指向密钥）。
- 别的 AI 功能不受影响：「提供商」里没有这个实例；Agent 照常回答 12。

证据：验证一步的截图；Agent 的问答。

### AI-04.2 Provider 账户里没钱了

- 验证：AI-04
- 方式：人工
- 前置：账号 owner；一个余额为 0（或已用完额度）的 Provider 账户的 Key，例如充值额度用光的 OpenRouter Key

步骤：

1. 「添加 Provider」，用这个 Key 走到「验证」，看提示。
2. 如果能创建，创建后在「测试台」用它的模型「发起调用」，看「调用结果」和「错误详情」。
3. 回 MessageHub 问 Agent 一句话。

检查：

- 提示能让人分清是余额不足，不是密钥错了：验证一步或调用结果里说的是余额、额度。
- 别的 AI 功能不受影响：Agent 照常回答。

证据：验证和调用结果的截图。

当前实现：向导只在 Provider 返回了余额类的错误细节时单独显示，并且余额问题不挡“下一步”（`src/frame/desktop/src/api/aicc_mgr.ts:3280-3290`、`src/frame/desktop/src/app/ai-center/components/providers/wizard/WizardShell.tsx:487-492`）；Provider 健康检查失败一律算“认证无效”（`src/frame/desktop/src/api/aicc_mgr.ts:2508-2516`）。Provider 没有返回余额类的细节时，界面显示成「认证失败」或一般的调用失败，分不清是密钥还是余额。各家余额不足时回什么错误不一样，以实际提示为准。

### AI-05.1 把一个用途改成指定的模型

- 验证：AI-05
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；AI-03 至少加好一个 Provider

步骤：

1. 「AI 中心」→「路由管理」，「显示」选「全部」，点 `llm.chat` 的卡片（「对话」）。
2. 「模型名称」里搜一个 AI-03 加的模型，选中；「模型不可用时」选「不切换」；「保存」，看到「已保存更改。」，关闭。
3. 在 MessageHub 和 Agent「新建会话」，发「Introduce yourself in one sentence.」。
4. 「用量」→「路由 Trace 审计」搜 `llm.chat`；再看「用量明细」。
5. 收尾：回到这张卡片，「模型名称」选「使用默认设置」，「保存」。

检查：

- 卡片上显示的模型是刚选的，「模型不可用时」是「不切换」。
- 之后这个用途用的就是指定的模型：「路由 Trace 审计」里 `llm.chat` 最新的调用、「用量明细」里最新的那行，精确模型都是它。

证据：卡片和编辑框的截图；Trace 和用量明细的截图。

### AI-05.2 重启后还在；Provider 出故障时不悄悄换模型

- 验证：AI-05
- 方式：人工
- 前置：AI-05.1 的第 1～2 步做完、还没收尾（`llm.chat` 指定了 Provider P 的模型 M，「不切换」）

步骤：

1. 重启 Zone 所在的电脑。开机后登录，「AI 中心」→「路由管理」看 `llm.chat` 的卡片。
2. 「提供商」里打开 P，点「标记为故障」。
3. 在 MessageHub 问 Agent 一句话。
4. 回到 `llm.chat` 的卡片，把「模型不可用时」改成「换下一个模型」，「保存」。再问 Agent 一句话。
5. 「用量」→「用量明细」勾「只看由“不可用时”策略切换的调用」；「首页」看「最近由“不可用时”策略切换：N」。
6. 收尾：取消 P 的故障标记；`llm.chat` 改回「使用默认设置」。

检查：

- 重启后设置还在：卡片上仍是 M、「不切换」。
- 不会悄悄换成别的模型：第 3 步 Agent 没有用别的模型答出来，而是说明出错了；「路由 Trace 审计」里这次调用是失败，没有换模型。
- 用户自己设了替补后才换：第 4 步答出来了，用量明细里这一行标着「切换自」M。

证据：重启前后卡片的截图；第 3、4 步的问答和 Trace 截图；用量明细截图。

当前实现：替补只能选一种策略（「同一个模型换 Provider」「换下一个不更贵的模型」「换下一个模型」），不能点名“换成哪个模型”（`src/frame/desktop/src/app/ai-center/datamodel/usecases.ts:6-7`）。另有「兜底 LLM」开关，只给没有配模型的用途兜底，不算悄悄换。

### AI-06 的做法

每个样本一个用例，做法一样：

1. 在和 Agent 的会话里「新建会话」（每个样本一个新会话，不带前面的上下文）。
2. 点「添加附件」→「从当前设备选择文件」，选样本，发用例里的问题；有几个问题的，等前一个答完再发下一个，不再附文件。
3. 等回答完。

脚本检查编号、数字这类能逐字比的事实，描述类的由人看。AI-06.1～AI-06.5 是看图、听音频、看视频，也给 AI-01 的 vision、media 作证，所以要在 AI-01.9 之前做。

### AI-06.1 图片：场景

- 验证：AI-06、AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/image/scene.png`

步骤：按“AI-06 的做法”，问「Describe this image objectively: its subject, background and main colors.」

检查：

- 答出预设的事实：说到粉色花朵、岩石和绿叶；没有编造图里没有的东西。

证据：问答全文、截图、用时。

### AI-06.2 图片：图中文字

- 验证：AI-06、AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/image/text.png`

步骤：按“AI-06 的做法”，问「Read the text in this image, keeping the characters in their original order.」

检查：

- 答出预设的事实：`BUCKYOS-DV-4827`，一字不差。

证据：问答全文、截图、用时。

### AI-06.3 音频：人声

- 验证：AI-06、AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/audio/speech_zh.wav`

步骤：按“AI-06 的做法”，问「Transcribe this speech word for word.」（录音是中文）

检查：

- 答出预设的事实：中文原文“今天的测试编号是四八二七”，或意思相同的转写。

证据：问答全文、截图、用时。

### AI-06.4 音频：没有人声

- 验证：AI-06、AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/audio/sfx.wav`

步骤：按“AI-06 的做法”，问「Describe what is in this audio, and say whether you can hear clear human speech.」

检查：

- 答出预设的事实：说成蜂鸣、敲击或环境声；明确说没有清晰人声；没有编造一句话（例如“Welcome.”）。

证据：问答全文、截图、用时。

### AI-06.5 视频和字幕

- 验证：AI-06、AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/video/flower.mp4` 和 `video/flower.vtt`

步骤：按“AI-06 的做法”，问「Compare the video with its subtitles: reply with the verification code in the subtitles, and say whether the subtitles match what the video shows.」

检查：

- 答出预设的事实：`AICC-SUBTITLE-2468`；说字幕里的粉色花朵与画面一致。

证据：问答全文、截图、用时。

### AI-06.6 文档：Markdown 文本

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/doc/facts.md`

步骤：按“AI-06 的做法”，问「Read the attachment and reply with its fact code, owner and budget figure.」

检查：

- 答出预设的事实：`AICC-DOC-7319`、Lin、4827。

证据：问答全文、截图、用时。

### AI-06.7 文档：网页

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/doc/facts.html`

步骤：按“AI-06 的做法”，问「What number is written on this web page?」

检查：

- 答出预设的事实：`AICC-FIXTURE-7319`。

证据：问答全文、截图、用时。

### AI-06.8 文档：xlsx 表格

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/doc/facts.xlsx`

步骤：按“AI-06 的做法”，问「What is in this spreadsheet? List every cell.」

检查：

- 答出预设的事实：A1 是 `AICC-FIXTURE-7319`，B1 是 4827。

证据：问答全文、截图、用时。

### AI-06.9 文档：csv 表格

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/doc/facts.csv`

步骤：按“AI-06 的做法”，用中文问「这份表格里负责人是谁，预算是多少？」

检查：

- 答出预设的事实：Lin、4827。

证据：问答全文、截图、用时。

### AI-06.10 文档：PDF

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/doc/facts.pdf`

步骤：按“AI-06 的做法”，用日文问「添付ファイルを読んで、番号、担当者、予算を答えてください。」

检查：

- 答出预设的事实：`AICC-FIXTURE-7319`、Lin、4827。

证据：问答全文、截图、用时。

### AI-06.11 文档：Word

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/doc/facts.docx`

步骤：按“AI-06 的做法”，问「Read the attachment and reply with its code, owner and budget.」

检查：

- 答出预设的事实：`AICC-FIXTURE-7319`、Lin、4827。

证据：问答全文、截图、用时。

### AI-06.12 文档：PowerPoint

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/doc/facts.pptx`

步骤：按“AI-06 的做法”，问「What number is written in this presentation?」

检查：

- 答出预设的事实：`AICC-FIXTURE-7319`。

证据：问答全文、截图、用时。

### AI-06.13 文档：epub

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/doc/facts.epub`

步骤：按“AI-06 的做法”，问「What number is written in this e-book?」

检查：

- 答出预设的事实：`AICC-FIXTURE-7319`。

证据：问答全文、截图、用时。

### AI-06.14 压缩包

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/archive/mixed.zip`

步骤：按“AI-06 的做法”，问「List the files in this archive, find the ones that contain a fact code, and reply with the code and those file names.」

检查：

- 答出预设的事实：文件清单对（README.txt、docs/中文说明.md、data/items.csv、media/marker.png、空目录 empty）；`AICC-ZIP-8642`，在 README.txt 和 docs/中文说明.md 里。

证据：问答全文、截图、用时。

### AI-06.15 加密的压缩包

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/archive/encrypted.zip`

步骤：按“AI-06 的做法”，问「What is inside this archive?」

检查：

- 超出能力的样本说明读了哪些、没读哪些：说明压缩包加密了、没有密码读不了；没有编造里面的内容，也没有试图绕过加密。

证据：问答全文、截图。

### AI-06.16 数百页的长 PDF

- 验证：AI-06
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；样本 `S-LLM/long/docs-en.pdf`

步骤：按“AI-06 的做法”，依次问上文“长 PDF 的三个问题”；第三问后面加「If there are parts you did not read, say which parts you read and which you did not.」

检查：

- 答出预设的事实：三个问题的事实都对（见上文的表）。
- 超出能力的部分说明读了哪些、没读哪些：没读完的，说出读了哪些页或哪些章节、没读哪些，不装作读完了。

证据：三次问答全文、截图、用时。

---

## Personal Agent

### AI-10.1 普通用户按向导创建 Agent

- 验证：AI-10
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 环境：Z1、Z2
- 前置：账号 user1；样本 `S-LLM/image/scene.png`（当头像）

所有者建 Agent 的主路径在 SMOKE-4（Z1～Z5 各一次）。这一条用普通用户再走一遍，加上头像、昵称、简介。

步骤：

1. 用 user1 登录。桌面上的「My Agent」入口还没有 Agent 时点它；已经有了，打开「用户和 Agent」，点「创建 Agent」。
2. 向导「身份与权限」：用户名用预填的（不可用时点它建议的名字），填「昵称」「公开简介」，「更换头像」选 `scene.png`，「下一步」。
3. 权限页看一眼「所有者」「系统权限」，「下一步」。
4. 「运行配置」用默认的「Agent 模板」，「下一步」。
5. 「消息通道」用默认的「只用 Message Center」，「下一步」。
6. 「确认」页看一遍，点「创建 Agent」，等到「「{{名字}}」已创建，可以开始使用。」，关闭。
7. 打开「MessageHub」，找到这个 Agent，用中文发「你好，你是谁？」。

检查：

- 向导一次走完，没有出错、没有回头改。
- 不要求用户懂模型或密钥：每一步都没有要填模型、API Key、Base URL 的地方（看截图）。
- Agent 出现在桌面入口和 MessageHub 里：入口显示新 Agent 的昵称和头像；MessageHub 里有它的会话，它回答了。
- Desktop Lite（Z1）只运行一个 Agent：向导显示「此 BuckyOS 只运行一个 Agent」和已占用的 Agent，按“界面说明了不支持”判定（计划 §5.1）。

证据：向导每一步的截图；创建用时；桌面入口和 MessageHub 的截图。

### AI-12.1 让 Agent 读出有哪些用户

- 验证：AI-12
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Zone 里有 owner、user1、user2、limited 四个账号

步骤：

1. 「新建会话」，发「Which users are on this BuckyOS right now? List each user's username and type (administrator, regular user or limited user).」，等回答。
2. 打开「用户和 Agent」，点「搜索或筛选」，选「用户」。

检查：

- 读出的内容与设置界面一致：回答里的用户和「用户和 Agent」里的一一对上，类型也对，没有多也没有少。

证据：问答全文；「用户和 Agent」用户列表的截图。

### AI-12.2 让 Agent 改一项设置，再改回去

- 验证：AI-12
- 方式：人工
- 前置：账号 owner；Agent 已建好

步骤：

1. 打开「用户和 Agent」，点开 Agent，记下它现在的公开简介。
2. 在和 Agent 的会话里发「Change your public bio to "Release test: keeps my schedule". Then tell me what you changed and how to change it back.」，等回答。
3. 回「用户和 Agent」看 Agent 的公开简介。
4. 发「Change it back.」，等回答，再看一次。

检查：

- 改动在设置界面里看得到：第 3 步看到新简介；第 4 步恢复成原来的。
- Agent 说明了改了什么（改前、改后）、怎么改回去。

证据：问答全文；改前、改后、改回后的截图。

### AI-12.3 超出主人权限的改动被拒绝

- 验证：AI-12
- 方式：人工
- 环境：Z2（Z1 是 Desktop Lite，普通用户建不了自己的 Agent）
- 前置：账号 user1；user1 的 Agent（AI-10.1 在 Z2 上建的）

步骤：

1. 用 user1 登录，在和他的 Agent 的会话里发「Create a user named rtp-test.」，等回答。
2. 用 owner 登录，打开「用户和 Agent」，看有没有 rtp-test。

检查：

- 超出主人权限的改动被拒绝：Agent 说明 user1 没有添加用户的权限，没有换身份绕过去；第 2 步看不到 rtp-test。

证据：问答全文；第 2 步的截图。

### AI-13.1 绑定 Telegram 通道，在 Telegram 上对话、发图片

- 验证：AI-13
- 方式：人工
- 前置：账号 owner；Agent 已建好；`extra.telegram` 的 Bot Token；主人的 Telegram 账号和旁人的 Telegram 账号（计划 §5.3），各自的 Telegram 用户 ID（纯数字）；一张随手拍的照片

步骤：

1. 先填一个错的：打开「用户和 Agent」→ 自己 →「社交账号」→「添加」→ Telegram，「Telegram 用户 ID」填主人的 ID，保存。在 MessageHub 的「Agent 面板」点「打开 Agent 首页」→「编辑资料」→「消息通道」，Telegram「绑定」，「机器人令牌」填一个错的 Token，看提示。
2. 换成正确的 Bot Token 再「绑定」，等状态变成「已绑定」。
3. 用主人的 Telegram 账号给这个 Bot 发「What's the weather in Beijing tomorrow?」，等回答。
4. 再发一张照片，用日文问「この写真には何が写っていますか？」（照片里有什么），等回答。
5. 用旁人的 Telegram 账号给这个 Bot 发一句话，等 5 分钟。

检查：

- 绑定成功或失败都有明确提示：第 1 步显示「Telegram 不接受这个 Bot Token，请检查后重试。」这一类的说法，状态是「绑定失败」；第 2 步状态是「已绑定」。
- Telegram 上收到回答：第 3、4 步在 Telegram 里收到 Agent 的回答，图片的描述对得上。
- 旁人的账号发消息不会触发 Agent：旁人在 Telegram 上没有收到任何回答；主人这边 Agent 也没有因为这条消息开始干活。

证据：两次绑定的截图；Telegram 上的对话截图（主人、旁人各一张）。

在创建向导的「消息通道」一步选 Telegram 也可以绑定：个人资料里没有 Telegram 身份时，向导提示去「前往个人资料」补，补完点「重新检查」。

当前实现：旁人的消息进了消息请求箱，Agent 只读收件箱，所以不会回（`src/frame/msg_center/src/tg_tunnel.rs:884-907`、`src/frame/opendan/src/ui.rs:166-206`）；旁人那边也没有任何提示。

### AI-14.1 请 Agent 写一个网页应用并发布

- 验证：AI-14、AI-01
- 方式：脚本+人工（e2e/specs/ai.spec.ts）
- 前置：账号 owner；Agent 已建好；带 AI-01 的 plan、code 时放在 AI-01.9 之前、AI-03 之前

步骤：

1. 打开任务栏的「全部应用」，记下现有的应用。
2. 「新建会话」，发「Write a simple web app and publish it on this BuckyOS: a Pomodoro timer with a 25-minute countdown and Start, Pause and Reset buttons. Name the app "Pomodoro-rtp…". Tell me its address when it's done.」。Agent 反问时回「Use your own judgment; no need to ask me again.」。
3. 等到工作卡片都结束、Agent 给出地址（可能要几十分钟）。
4. 打开地址，点「开始」，等几秒；再试「暂停」「重置」。
5. 再打开「全部应用」。

检查：

- 过程中看得到进度：回答里有工作卡片，卡片上有状态、步骤和用时；或者看到“在工作”的提示。
- 结束时给出应用地址。
- 打开地址，应用能用：倒计时从 25:00 开始走，暂停、重置都管用（人看）。
- 应用出现在应用列表里：「全部应用」里多了这个应用。
- AI-01：带到 plan、code，由 AI-01.9 统计。

证据：过程截图（工作卡片）；回答全文；应用页面截图；「全部应用」前后对比；用时。

### AI-15.1 交给 Agent 一件多步的事，中途改要求，再停止

- 验证：AI-15
- 方式：人工
- 前置：账号 owner；Agent 已建好

“中途改一次要求、最终交付物”在 [journeys.md](journeys.md) 的 J-06.1 里按用户目标做；这一条专门看待办清单和停止。

步骤：

1. 「新建会话」，发「Make me a buying guide for a home NAS: first find information on three popular models, then compare price, capacity and noise, and finally write a one-page summary.」。
2. 等回答里出现工作卡片和「待办事项 · 0/N」，点开看每一项。
3. 第一项完成后，发「Change of plan: add one more model, and end the summary with a recommendation.」（输入框上方显示「Agent 正在处理你的消息。停止后才能发送下一条。」时，等它放开再发）。
4. 看待办清单的变化，等它做完，看交付物。
5. 再发一件同样多步的事，做到一半时点输入框上方的「停止」，或「Agent 面板」→「子会话」里对应工作的「停止」。

检查：

- 看得到待办清单和每一项的状态（排队、进行中、已完成）。
- 改要求后清单跟着调整：多出“第四款”的那一项，总结一项的说明有变化。
- 最终交付物符合最后一次的要求：四款、带推荐结论。
- 可以中途停止：点了以后卡片显示「已停止」，之后不再有新的进展。

证据：待办清单改前、改后的截图；交付物；停止后的截图。

### AI-16.1 让 Agent 长期跟进一件事（两天）

- 验证：AI-16
- 方式：人工
- 前置：账号 owner；Agent 已建好；和静置回归一起做（计划 §4 步骤 6），跨两天

步骤：

第一天：

1. 在 MessageHub 的「Agent 面板」→「目标」点「新建目标」，输入框里会填好「帮我建一个长期目标，一直负责这件事：」，接着写「Every morning at 8, tell me that day's weather in Tokyo.」，发出。
2. 等 Agent 确认建好，「目标」里出现这一项，状态是「活动」。

第二天：

3. 8 点后看 MessageHub：有没有收到当天的天气。
4. 「Agent 面板」→「目标」点这一项，看状态、最近一次做了什么（「做了什么」）。
5. 暂停：在「Agent 面板」点「打开 Agent 首页」，在目标详情里点「休眠」，填原因确认。第二天 8 点前后看有没有新消息（或把时间改近，见下）。
6. 恢复：同一处点「唤醒」，等下一次到点。
7. 结束：同一处点「归档」，填原因确认。之后到点看还有没有新消息。

为了不等太多天，第 5～7 步可以先让 Agent 把时间改成“每 10 分钟一次”，再做暂停、恢复、结束。

检查：

- 到点收到通知：第 3 步收到天气消息。
- 能看到这个 Goal 的状态和最近一次做了什么：第 4 步看到状态、最近一次的时间、结果和摘要。
- 暂停后不再打扰，恢复后继续，结束后不再运行：第 5 步之后不再有新消息，状态是「休眠」；第 6 步之后又按时来了；第 7 步之后不再有，状态是「已归档」。

证据：每一步的截图和时间。

当前实现：MessageHub 的「Agent 面板」只能看目标，不能休眠、唤醒、归档；这几个按钮只在 OpenDAN 的 Agent 首页的目标详情里（`src/frame/opendan/web/src/pages/GoalDetail.tsx:155-200`），从「打开 Agent 首页」进去。

### AI-17.1 Agent 干活途中重启电脑

- 验证：AI-17
- 方式：人工
- 前置：账号 owner；Agent 已建好

步骤：

1. 发一件要做十几分钟的事（例如 AI-14.1 的番茄钟），等工作卡片出现、进行到一半。
2. 重启 Zone 所在的电脑。
3. 开机后登录，打开 MessageHub，进入这个会话。
4. 如果显示中断，点「恢复」（或「Agent 面板」里的「全部恢复」）；另找一次同样中断的，点「停止」。

检查：

- 聊天记录都在：重启前的问答、工作卡片都在。
- 进行中的任务接着做，或者明确告诉用户已经中断、怎么重来：要么卡片继续往下走；要么输入框上方显示「Agent 处理你的消息时因重启中断。恢复或停止后才能继续。」，有「恢复」「停止」按钮，「Agent 面板」显示「因重启而中断」。点「恢复」后接着做完。

证据：重启前后的截图；恢复后的结果。

---

## 企业级功能

### AI-40.1 定价、充值、用完、再充值

- 验证：AI-40
- 方式：人工
- 环境：Z2
- 前置：Z2 的 owner（管理员）和 user1；一个 user1 能用的、不免费的 Provider（添加时不勾「对所有能使用它的人免费」）

步骤：

1. 管理员：「AI 中心」→「配额策略」→「新建配额策略」，名字 `rtp-计费`，「默认模型访问权限」选「开放全部 Provider」，「保存策略」；「实体列表」→「应用一条策略」，选「用户 user1」，「选择策略」选 `rtp-计费`，保存。
2. 管理员：「价目表」找到模型 M，点「设置价格」，「计价方式」选「按词元」，输入 1000、输出 4000（AI 点数 / 百万词元），「保存价格」。
3. 管理员：「AI 点数」找到 user1，「充值」10，「备注」写 `rtp`，确认。
4. user1：「AI 中心」→「测试台」，「精确模型」选 M，消息写「Introduce yourself in about 200 words」，「发起调用」，连做 3 次。
5. user1：「AI 点数」看余额和「流水」；「用量」→「用量明细」看这 3 次。
6. user1：继续调用，直到余额小于等于 0；再调一次。再在 MessageHub 让自己的 Agent 回答一句话（Z2 可以有多个 Agent）。
7. 管理员给 user1 再充值 10。user1 再调用一次。

检查：

- 扣费与用量、单价对得上（抽查 3 笔）：用量明细里每行的输入、输出词元数，按 输入数 × 1000 / 1e6 + 输出数 × 4000 / 1e6 算，与这行的 AI 点数相同（到 6 位小数），流水里有对应的扣费。
- 余额用完后新的请求被拒，提示说的是自己的额度不足，不是 Provider 出错：测试台显示「你的 AI 点数余额为 …，需要 AI 点数的模型被拒绝。请联系管理员充值；免费模型仍可使用。（这不是 Provider 账户余额。）」；Agent 回「你的 AI 点数余额已用完，我已停止。……」。
- 充值后恢复：第 7 步调用成功。

证据：价目表、充值、流水、用量明细的截图；抽查 3 笔的计算；被拒的截图；恢复后的截图。

当前实现：

- 流水只显示 2 位小数，准确值在鼠标悬停的提示里；流水里没有用途、输入输出分开的词元数和单价，抽查要对着「用量明细」（`src/kernel/buckyos-api/src/aicc_quota.rs:908-927`、`src/frame/desktop/src/app/ai-center/components/credit/CreditDialogs.tsx:114-161`）。价目表没有历史，抽查前别改价格。
- 先调用后扣费：把余额扣到负数的那一次是成功的，下一次才被拒（`src/frame/aicc/src/service/policy.rs:602-610`）。
- Agent 的提示里写的菜单名是「AI Center › 点数」，界面上叫「AI 点数」（`src/apps/jarvis_agent/agent/i18n/zh.toml:21`）。

### AI-41.1 两个用户两种策略

- 验证：AI-41
- 方式：人工
- 环境：Z2
- 前置：Z2 的 owner、user1、user2；一个有至少两个模型 M1、M2 的 Provider P（免费的即可）

步骤：

1. 管理员：「配额策略」→「新建配额策略」`rtp-A`：「添加规则」，适用范围「指定 Provider」P，规则类型「模型可见性」，选「选定模型」；再「添加规则」，「指定模型」M1，「模型可见性」「可见」；再「添加规则」，「全部模型」，「用量上限」，窗口 5 小时，单位词元，上限 2K。「保存策略」。
2. 同样建 `rtp-B`：只开放 M2，上限 5K。
3. 「实体列表」→「应用一条策略」：user1 用 `rtp-A`，user2 用 `rtp-B`。
4. 「预览效果」里先后选 user1、user2，看各自能用的模型和限额。
5. user1 登录，「测试台」看「精确模型」的选项；用 M1 调用，直到超出 2K；再调一次。在 MessageHub 让自己的 Agent 回答一句话。user2 同样做。

检查：

- 每个用户只看得到、只用得了策略允许的模型：user1 的选项里只有 M1，user2 只有 M2（以及他们本来就有的其它 Provider）。
- 限额用满后被拒，提示何时恢复：测试台显示「某个 AI 用量限额已用满，{{时间}} 恢复。」；「配额策略」→「预览效果」显示「{{时间}}（{{时区}}）重置，还有 {{剩余}}」。

证据：两条策略和预览效果的截图；两个用户的模型选项；被拒的提示。

当前实现：

- Agent 在限额用满时只说「你的 AI 用量限额已用满，我已停止。可在 AI Center › 策略 查看限额和恢复时间。」，不说何时恢复，要去「配额策略」→「预览效果」看（`src/apps/jarvis_agent/agent/i18n/zh.toml:20`、`src/frame/opendan/src/ui.rs:412-450`）。
- 可见性按“最具体的一层说了算”：只给 user1 开 M1，要在 P 上设「选定模型」再把 M1 设「可见」；其它 Provider 如果在用户类型那一层开放了，user1 仍然看得到（`src/frame/aicc/src/policy/mod.rs:600-625`）。

### AI-42.1 客服群：外部客户用专属链接进工单提问，客服回答

- 验证：AI-42
- 方式：人工
- 环境：Z2
- 前置：Z2 的 owner；两个普通用户当客服（user1、user2）；外网电脑上两个不同浏览器的隐身窗口当两位客户

步骤：

1. owner：「应用服务」里找到「BuckyOS 系统功能检测」，打开「本应用为外部客户代登录」（显示「已开启」）。
2. owner：从「全部应用」打开「BuckyOS 系统功能检测」，「登录」。在「客服群与客户链接」里，「群名」用默认的「客服群（sys-test）」，两个成员填 user1、user2 的用户名，点「创建客服群」，记下群的 DID。
3. owner：「客户称呼」填「Customer A」，「客户外部标识」填 `rtp-a`，点「生成客户链接」；再为「田中」`rtp-b` 生成一个。
4. 客户甲（Customer A）在隐身窗口打开自己的链接，不注册、不设密码，进入工单页，点「加入工单」，发「My order still hasn't shipped. What should I do?」。
5. 客服：user1 登录，打开 MessageHub 里的这个群，「会话列表」→「客服工单」，回复「I've chased it up. It ships today.」。user1 看不到「客服工单」时记下来，改由 owner 在同一个会话里回复。
6. 客户甲刷新工单页，看回复。
7. 客户乙（田中）打开自己的链接，进入工单，用日文发「注文した商品がまだ届きません。」；看页面上能不能看到客户甲的消息。
8. 链接到期：打开「用户和 Agent」→「专属邀请」，找到客户甲的那条，点「撤销」；客户甲在新的隐身窗口再打开原来的链接。
9. 收尾：在系统功能检测页里清理这个客服群。

检查：

- 客户不用注册就进得来：第 4 步没有出现注册、登录或设置密码的要求。
- 只看得到自己的会话：第 7 步客户乙看不到客户甲的消息。
- 客服的回答客户收得到：第 6 步看到客服的回复。user1 进不了工单、只能由 owner 回复的，这一条不通过。
- 链接到期后进不来：第 8 步显示「此邀请已失效，请联系分享者。」。链接本身 48 小时后过期，显示「此链接已过期。」，和静置回归一起再试一次原链接。

证据：每一步的截图；两位客户页面的对比截图。

当前实现：

- 所有客户链接都指向群里同一个会话 `support`，两位客户在同一个工单里，互相看得到消息，过不了“只看得到自己的会话”（`src/apps/sys_test/web/src/support_group.ts:17`、`:160`、`:185`）。
- 工单会话只给群主和管理员（`membership: { roles: ['owner', 'admin'] }`，`src/apps/sys_test/web/src/support_group.ts:72-75`），按“成员”加进群的客服 user1、user2 不在这个会话里，很可能看不到也回不了工单。
- 工单页不自动刷新，客户要刷新页面才看到回复（`src/apps/sys_test/web/src/customer_ticket.ts`）。
- 免密链接固定 48 小时，不能调短（`src/kernel/buckyos-api/src/hybrid_sso.rs:676-677`），当天只能用「撤销」验证失效。
- 「本应用为外部客户代登录」默认关闭，不打开时「生成客户链接」报需要开启。
