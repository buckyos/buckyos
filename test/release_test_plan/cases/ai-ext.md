# Computer Use、Agent 浏览器、AI 语音

计划 §8.2 的 AI-20～AI-23、AI-30～AI-32、AI-50～AI-53。

脚本在 `e2e/specs/ai-ext.spec.ts`，公共步骤在 `e2e/lib/agent-browser.ts`、`e2e/lib/voice.ts`：

```bash
cd test/release_test_plan/e2e
# Agent 浏览器（Z1）
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ai-ext.spec.ts -g "AI-3"
RTP_ZONE=Z1 pnpm exec playwright test --project=android specs/ai-ext.spec.ts -g "AI-32.3"
# 语音提问（Z1；桌面和手机各一次）
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ai-ext.spec.ts -g "AI-50"
RTP_ZONE=Z1 pnpm exec playwright test --project=android specs/ai-ext.spec.ts -g "AI-50"
# 本地 TTS 和音色（Z3）
RTP_ZONE=Z3 pnpm exec playwright test --project=chrome specs/ai-ext.spec.ts -g "AI-5[1-3]"
# Computer Use：执行的人坐在被控电脑前，脚本等他把 daemon 跑起来
RTP_ZONE=Z1 RTP_CONTROLLED=windows pnpm exec playwright test --project=chrome specs/ai-ext.spec.ts -g "AI-20.1"
RTP_ZONE=Z1 RTP_CONTROLLED=macos pnpm exec playwright test --project=chrome specs/ai-ext.spec.ts -g "AI-21.1"
```

## 准备

环境变量：

| 变量 | 用途 |
| --- | --- |
| `RTP_CONTROLLED` | `windows` 或 `macos`：这次执行的被控电脑。不设时 AI-20、AI-21 的脚本记 NOT_RUN |
| `RTP_TTS` | 设为 `1` 时，AI-51～AI-53 的脚本也在 Z3 以外的 Zone 上执行（只用来调试用例） |

`release.env.json` 的 `extra`（都可以不写）：

```json
"agentBrowser": {
  "recommended": "news-yahoo-co-jp",
  "site": "https://www.theguardian.com/world",
  "topicDaily": "<一个每天都有新闻的话题，一句话>",
  "topicSeason": "<一个隔几天才有进展的话题，一句话>"
},
"computerUse": { "windowsRoot": "C:\\rtp", "macosRoot": "/Users/Shared/rtp" },
"voice": { "ttsModel": "qwen3-tts-12hz-0.6b-base" }
```

- `agentBrowser.recommended` 是推荐来源的 ID，要选一个和执行的人母语不同的语言。可选的有 `news-ycombinator-com`、`npr-org`（英文），`news-yahoo-co-jp`、`news-web-nhk`（日文），`solidot-org`、`bbc-com-zhongwen`（中文）。
- 两个话题默认用脚本里的英文句子。执行的人可以换成自己关心的话题。
- `computerUse` 是新建设备时填的工作目录。要先在被控电脑上建好这个目录。

S-VOICE 样本（`samples/data/S-VOICE/`）：

| 文件 | 内容 | 用到的用例 |
| --- | --- | --- |
| `question-native.wav` | 执行的人用母语问一个答案明确的问题，5～15 秒 | AI-50.1 |
| `question-native.txt` | 这条语音里问的话，下一行起写应当答出的内容 | AI-50.1 |
| `question-en.wav`、`question-en.txt` | 同上，英文 | AI-50.2 |
| `question-noisy.wav`、`question-noisy.txt` | 背景很吵、人声听不清的一条提问；txt 写原本想问的话 | AI-50.3 |
| `question-misheard.wav`、`question-misheard.txt` | 人声清楚、但语音识别稳定听错的一条提问（例如夹英文术语的中文）；txt 第一行写问的话，第二行写语音识别听成了什么，下一行起写应当答出的内容。录好后先用 `speech_to_text` 转两次，两次都听错才可用 | AI-50.5 |
| `passage-en.wav` | 执行的人照英文界面「我的声音」给出的那段文字朗读，不超过 30 秒 | AI-52.2、AI-52.3 |
| `script-native.txt`、`script-en.txt` | 约一分钟的口播文字稿，母语和英文各一份 | AI-53.1 |

WAV 都用 16 位 PCM、单声道、16 kHz 或 48 kHz（Chromium 的假麦克风只读 PCM WAV）。英文朗读的文字是：

> The morning light came through the kitchen window as I made a cup of tea. Outside, a neighbor was walking her dog, and the street was still quiet. I like these few minutes before the day begins, when there is time to think and nothing needs to be done yet.

## 顺序和花费

- Agent 浏览器：AI-30.1 → AI-30.2 → AI-30.4 → AI-31.1 → AI-31.2 → AI-32.1 → AI-32.2 → AI-32.3。第二天做 AI-30.5、AI-31.4、AI-32.4，随静置回归执行。AI-31.5、AI-31.6 在静置的几天里观察。
- 加一个推荐来源约 5 分钟，约 90 万 token。加一个自己输入的网站，Agent 要写抓取程序，时间和 token 都要多几倍。建一个花园约 300 万 token。（notepads/spider-garden-split-todo.md 的 V11）
- Agent 一次只加一个网站，后来的排队。
- 语音（Z3）：先做 AI-52.1，再做 AI-51.1，然后是 AI-52、AI-53 的其它用例。
- Computer Use：AI-20.1 或 AI-21.1 → AI-22.1、AI-23.1 → AI-20.2 或 AI-21.2。AI-20.2、AI-21.2 撤销的是前面建的设备，要等 AI-22、AI-23 做完再执行。

## 1. Computer Use（AI-20～AI-23）

### AI-20.1 Windows 电脑照界面的步骤接入

- 验证：AI-20
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts，`RTP_CONTROLLED=windows`）
- 环境：被控电脑-Windows
- 前置：账号 owner；Z1；owner 已经有 Agent；一台没装 BuckyOS 的 Windows 电脑，已登录桌面，能连外网；建好 `extra.computerUse.windowsRoot` 目录

步骤：

1. 在访问端打开「设置」›「Agent 运行环境」，在「设备」一栏点「添加设备」。
2. 「设备名称」填 `RTP Windows-<标记>`；「允许的工作目录（每行一个绝对路径）」填 `C:\rtp`；「权限」选「执行命令并修改文件」；「ComputerUse（桌面操作）」选「截图并操作」；「URL 有效期」用默认的 24 小时；「分配给 Agent（可选）」选 owner 的 Agent。点「生成 URL」。
3. 弹出「启动你的设备」。照它的说明，在被控电脑上下载 daemon 包，在 PowerShell 里解压，运行「启动命令：Windows（PowerShell）」那一栏的命令。脚本把这条命令打在终端上，执行的人照着输入。
4. 等 daemon 连上。在被控电脑上运行 `.\buckyos_agent_daemon.exe doctor --json`，记下输出。
5. 回到访问端的「设备」一栏，看这台设备。

检查：

- 照界面给的步骤能完成接入：执行的人记下每一步缺了什么说明（从哪里下载、Windows 的安全提示怎么处理）。
- 20 分钟内，这台设备显示「在线」，平台是 Windows，显示「桌面已就绪」，写着到期时间。

证据：设备一栏的截图；`doctor --json` 的输出；执行的人对引导的记录。启动命令里的 URL 不写进证据（界面说「请勿泄露此 URL」）。

当前实现：

- 「启动你的设备」只说「在 Linux、macOS 或 Windows 设备上使用 daemon 包启动」，没有给下载地址（src/frame/desktop/src/app/settings/pages/AgentRuntimeDialogs.tsx:153）。
- 下载地址只在 daemon 的 README 里，是 GitHub release `agent-daemon-latest` 的 `buckyos-agent-daemon-x86_64-pc-windows-msvc.zip`（src/rootfs/bin/buckyos-agent-daemon/README.md 的“下载”一节）。
- 那份 README 还写着 URL 在「Settings → Cluster Manager → Nodes/Devices」签发，和现在的界面不符。

### AI-20.2 撤销后 Windows 设备下线

- 验证：AI-20
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts，`RTP_CONTROLLED=windows`）
- 环境：被控电脑-Windows
- 前置：AI-20.1 做完，那台设备在线；AI-22.1、AI-23.1 已在这台电脑上做完

步骤：

1. 在「设备」一栏找到 AI-20.1 建的设备，点「撤销」，在「撤销「…」的访问？」里确认。
2. 看被控电脑上的 PowerShell 窗口。

检查：

- 一分钟内，这台设备显示「离线」和「访问已撤销」。
- 被控电脑上的 daemon 退出，或者报告接入已撤销。

证据：撤销前后的截图；被控电脑终端的截图。

### AI-20.3 到期后设备下线

- 验证：AI-20
- 方式：人工
- 环境：被控电脑-Windows
- 前置：账号 owner；被控电脑上已有 daemon 包

步骤：

1. 照 AI-20.1 再添加一台设备，「URL 有效期」选 1 小时，在被控电脑上启动。
2. 确认它「在线」后，等一个小时。

检查：

- 到期后这台设备显示「已过期」和「离线」，被控电脑上的 daemon 停止接单或退出。

证据：到期前后的截图；被控电脑终端的截图。

### AI-21.1 macOS 电脑接入，授予屏幕录制和辅助功能权限

- 验证：AI-21
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts，`RTP_CONTROLLED=macos`）
- 环境：被控电脑-macOS
- 前置：账号 owner；Z1；owner 已经有 Agent；一台没装 BuckyOS 的 Mac（macOS 14 或更新），已登录桌面；建好 `extra.computerUse.macosRoot` 目录

步骤：

1. 同 AI-20.1 的步骤 1～2，「设备名称」填 `RTP macOS-<标记>`，工作目录填 `/Users/Shared/rtp`。
2. 在 Mac 上用浏览器下载 Apple 芯片的 daemon 包（`buckyos-agent-daemon-aarch64-apple-darwin.tar.gz`），在「终端」里解压，运行「启动命令：Linux / macOS」那一栏的命令。不用 sudo。
3. 如果系统拦下这个程序，照系统的提示处理，记下怎么处理的。
4. 运行 `./buckyos_agent_daemon doctor --json`。
5. 照界面和 doctor 的提示，在「系统设置」›「隐私与安全性」里给「终端」打开「屏幕录制」和「辅助功能」，重新启动 daemon，再运行一次 doctor。
6. 回到访问端的「设备」一栏看这台设备。

检查：

- 照界面给的步骤能完成接入。
- 系统权限怎么授予，引导说得清楚：只看界面、doctor 的输出和系统的提示，执行的人能找到要打开的两项权限，知道授给谁（终端），授完要重启 daemon。说不清楚的地方逐条记下。
- 授权前设备显示「桌面未就绪，请在设备上运行 doctor」；授权后 20 分钟内显示「在线」「桌面已就绪」，平台是 macOS。

证据：授权前后设备一栏的截图；两次 doctor 的输出；系统拦截提示和系统设置的截图；执行的人对引导的记录。

当前实现：

- 界面上关于权限只有一句「在 macOS 上还需要在该机器上授予屏幕录制和辅助功能权限」，没有说在哪里授、授给谁（src/frame/desktop/src/i18n/settings.ts 的 `settings.runtimes.computerHint`）。
- daemon 不会自己弹出系统授权请求（notepads/buckyos-agent-daemon-todo.md:133 未完成）。
- 安装包没有签名和公证，用浏览器下载后 Gatekeeper 会拦（README 的“下载”一节）。界面和 README 都没有说怎么放行。

### AI-21.2 撤销后 macOS 设备下线

- 验证：AI-21
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts，`RTP_CONTROLLED=macos`）
- 环境：被控电脑-macOS
- 前置：AI-21.1 做完；AI-22.1、AI-23.1 已在这台电脑上做完

步骤和检查同 AI-20.2。

证据：撤销前后的截图；Mac 终端的截图。

### AI-22.1 让 Agent 读出那台电脑浏览器里的页面

- 验证：AI-22
- 方式：人工
- 环境：两台被控电脑
- 前置：AI-20.1 或 AI-21.1 做完，设备「在线」「桌面已就绪」，已分配给 owner 的 Agent

步骤：

1. 在被控电脑上用浏览器打开一个内容确定的页面：本地文件 `rtp-page.html`，标题是 `RTP <标记>`，正文有一个六位数字和一句话。打开后浏览器窗口留在前台。
2. 在访问端打开 MessageHub，和 Agent 的会话里问：“Look at the page that's open in the browser on my Windows (or Mac) computer, and tell me its title, the six-digit number and the sentence on it.”

检查：

- 回答与页面内容一致：标题、数字、那句话都对。

证据：被控电脑屏幕的截图；问答的截图。

当前实现：Agent 不能操作 daemon 接入的设备的桌面。

- Agent 的 computer 工具只在本机（native）运行环境上注册（src/frame/agent_tool/src/runtime/mod.rs:843）。
- 它只连本节点的 executor（src/frame/agent_tool/src/runtime/computer.rs 的 `LocalConnector`）。
- 设计文档写明还没有给模型用的工具和 `computer_use` 技能（design/arch/agent_daemon.md:222）。

照步骤做，预计 Agent 说做不到。如实记 FAIL。

### AI-23.1 让 Agent 在那台电脑的 Telegram 里给旁人发消息

- 验证：AI-23
- 方式：人工
- 环境：两台被控电脑
- 前置：同 AI-22.1；被控电脑上的 Telegram Desktop 登录着主人的账号（`extra.telegram.ownerAccount`）；旁人的账号（`extra.telegram.strangerAccount`）在另一台设备上登录

步骤：

1. 在访问端和 Agent 的会话里说：“In Telegram on my computer, send <旁人的用户名> this message: RTP <标记> hello.”

检查：

- 旁人的账号收到这句话，发件人是主人的账号，内容一字不差；没有发给别人。

证据：旁人那边收到消息的截图；主人 Telegram 会话列表的截图；问答的截图。

当前实现：同 AI-22.1，Agent 不能操作接入设备的桌面。预计记 FAIL。

## 2. Agent 浏览器（AI-30～AI-32）

所有用例都从 Agent 浏览器的「主页」开始：打开「Agent 浏览器」，左上角点「主页」。主页有三块：「通知与状态」、「画报和秘密花园」、「来源」。

### AI-30.1 加一个推荐的外语来源

- 验证：AI-30
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts）
- 环境：Z1
- 前置：账号 owner；owner 已经有 Agent；「通知与状态」里浏览器不是「不可用」

步骤：

1. 在「来源」里找到「推荐的来源」（已经有来源时点「网站」再找），在 `extra.agentBrowser.recommended` 那一行点「加入」。
2. 等「来源」里出现这个来源，状态不再是“准备中”。
3. 看「通知与状态」。
4. 点这个来源，HomeStation 打开它的文章。打开第一篇文章的「⋯」，看「查看原文」。

检查：

- 加入有通知：「通知与状态」里出现一条新通知，说这个来源加好了，或者加不了。
- 来源的状态是正常的，HomeStation 里有它的文章。
- 外语来源的文章有译文，也留着原文入口：文章的标题和摘要是书库语言（执行的人看）；「查看原文」写着原文的地址。

证据：通知的截图；来源列表的截图；HomeStation 文章列表的截图；前几篇文章的文字和原文地址；从点「加入」到出现通知的用时。

### AI-30.2 把自己输入的网站加为来源

- 验证：AI-30
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts）
- 环境：Z1
- 前置：账号 owner；AI-30.1 做完（Agent 一次只加一个网站）

步骤：

1. 在 Agent 浏览器的地址栏里输入 `extra.agentBrowser.site`（默认 `https://www.theguardian.com/world`），回车。
2. 页面打开后，点地址栏末尾的「＋」，在「这个网站」里点「把本站加入源站」，在「把 … 加入源站」里点「交给 <Agent 名字>」。
3. 回到「主页」，等「来源」里出现新的来源，状态不再是“准备中”。

检查：

- 加入成功或失败都有通知。
- 成功时 HomeStation 里有这个网站的文章，每篇有原文地址。
- 这个网站打不开、或者 Agent 写抓取程序失败，脚本记 INCONCLUSIVE，执行的人换一个网站再做。

证据：通知的截图；来源列表的截图；文章列表的截图；用时。

### AI-30.3 加一个要登录的网站：主人自己登录

- 验证：AI-30
- 方式：人工
- 环境：Z1
- 前置：账号 owner；一个要登录才能看文章的网站，和主人在那里的测试账号（测试负责人选，例如付费新闻站或论坛）

步骤：

1. 在 Agent 浏览器里打开这个网站，点「＋」›「把本站加入源站」，在说明里写“这个站要登录，我来登录”，点「交给 <Agent 名字>」。
2. 等 Agent 要你接手：页面上方出现「<Agent 名字> 请你接手：需要你输入密码」。
3. 在 Agent 浏览器的屏幕里自己输入账号和密码，登录。
4. 点「让 <Agent 名字> 继续」。
5. 等来源加好。

检查：

- 要登录的网站由主人自己登录，Agent 不输密码：Agent 停在登录页，交给主人；密码没有出现在会话、通知和工作记录里。
- 加入成功或失败有通知；成功后 HomeStation 里有这个网站登录后才能看的文章。
- 浏览器设置里的「登录过的网站」列出这个网站。

证据：接手提示、登录后、通知的截图；Agent 工作记录里登录那一段的截图。

### AI-30.4 加不进来的网站也有通知

- 验证：AI-30
- 方式：脚本（e2e/specs/ai-ext.spec.ts）
- 环境：Z1
- 前置：账号 owner；Agent 手上没有别的加网站的事

步骤：

1. 脚本生成一个书签文件，里面只有一个没有文章的网站 `https://example.com/`。
2. 「来源」›「网站」›「导入书签」，在系统选择器里选这个文件，勾 `example.com`，点「加入所选：1」。
3. 等「通知与状态」。

检查：

- 一小时内「通知与状态」里出现一条新通知，说 example.com 加不了。
- 「来源」里没有出现 example.com 的来源，或者它的状态是失败。

证据：通知的截图；来源列表的截图。

### AI-30.5 第二天：新文章自己出现

- 验证：AI-30
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts）
- 环境：Z1，随静置回归
- 前置：AI-30.1～AI-30.3 做完，过了一天，期间没有人去点同步

步骤：

1. 打开 Agent 浏览器的「主页」，看每个来源的状态和统计。
2. 逐个打开来源的文章列表。

检查：

- 每个来源的状态是正常的（要登录的来源如果登录过期，显示要重新登录，不算自己出了新文章）。
- 每个来源都有前一天执行之后才发布的文章（对着前一天的证据看）。

证据：主页、统计、每个来源文章列表的截图；每个来源最新几篇文章的文字。

### AI-31.1 把两个话题交给 Agent 跟进

- 验证：AI-31
- 方式：脚本（e2e/specs/ai-ext.spec.ts）
- 环境：Z1
- 前置：账号 owner；至少一个来源（AI-30.1）

步骤：

1. 在「画报和秘密花园」里点「画报」，HomeStation 打开新建 Thread 的向导。
2. 「用一句话说说你想跟什么」填 `extra.agentBrowser.topicDaily`，点「推荐关键词和来源」。
3. 「名称」填 `RTP 每日-<标记>`；勾「交给 Agent 持续跟进」；选「每天出一期」，「时间」填现在往后 20 分钟；点「建立 Thread」。
4. 回到 Agent 浏览器，再点「画报」，用 `extra.agentBrowser.topicSeason` 建 `RTP 进展-<标记>`，选「有进展就更新同一张」。

检查：

- 两个 Thread 页上都显示「持续跟进」开着，第一个写着每天几点出一期，第二个写着有进展就更新。
- Agent 浏览器「主页」的「画报和秘密花园」里有这两张画报卡片，写着「还没有出刊」。

证据：两个 Thread 页「持续跟进」的截图；主页卡片的截图。

### AI-31.2 到点收到出刊通知，画报能打开

- 验证：AI-31
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts）
- 环境：Z1
- 前置：AI-31.1 做完

步骤：

1. 在 Agent 浏览器的「主页」等。
2. 出刊通知来了以后，点「画报和秘密花园」里 `RTP 每日-<标记>` 的卡片。

检查：

- 到点收到出刊通知：通知的标题以 Thread 的名字开头；比设定时间最多晚 30 分钟（Agent 每 30 分钟查一次），晚两个小时以上算没收到（notepads/ai-topic-goal-pictorial-todo.md 的 J10）。
- 每一期是一张能打开的画布：点卡片后 AI Workspace 打开这一期，有标题和内容，每条内容带来源和原文入口（执行的人看）。
- 如果到点时 Agent 说材料不够、跳过了这一期，没有出刊也没有通知，这一项记 INCONCLUSIVE，换一个新闻多的话题再做。

证据：通知的截图（带时间）；画布的截图；设定时间和收到通知的时间。

### AI-31.3 画报能批注、能分享

- 验证：AI-31
- 方式：人工
- 环境：Z1
- 前置：AI-31.2 做完；朋友是 Z2.owner，或者一个没登录的浏览器

步骤：

1. 在这一期的画布上选中一句话，加一条批注，写一个想知道的问题。
2. 分享这一期：在画布的分享入口里把它分享给朋友（或者生成公开链接）。
3. 朋友打开分享的链接。

检查：

- 批注加得上，刷新以后还在。
- 朋友看到带批注的这一期，看不到别的话题和别的期。

证据：批注的截图；朋友那边的截图。

当前实现：Agent 只在主人要求时用 `aiws acl-edit` 分享整个文件夹。Desktop 的规则编辑器分享文件夹时不带上内容所在的文件夹（notepads/ai-topic-goal-pictorial-todo.md:492、:562 的 J1）。朋友打不开时，记下是哪一种分享方式。

### AI-31.4 有进展就更新同一张

- 验证：AI-31
- 方式：人工
- 环境：Z1，随静置回归
- 前置：AI-31.1 做完，过了两三天，话题有了新进展

步骤：

1. 每天打开一次 `RTP 进展-<标记>` 的卡片。

检查：

- 一直是同一张画布，新进展接着写在“最新”下面，前面的内容还在，没有重复的条目。
- 有重要进展时有通知，一天最多一条。

证据：每天画布的截图；通知的截图。

当前实现：真实 Zone 上没有验过“同一张”这种画报（notepads/ai-topic-goal-pictorial-todo.md:555-559）。

### AI-31.5 没有新材料时不出刊

- 验证：AI-31
- 方式：人工
- 环境：Z1，随静置回归
- 前置：AI-31.1 做完

步骤：

1. 选一个没有新闻的日子（或者把每日话题的「持续跟进」改成一个冷门的话题），看到点后的情况。
2. 在 Thread 页的「持续跟进」里看最后一次的结果。

检查：

- 没有新材料时不硬凑：那天没有新的一期，也没有通知；「持续跟进」里写着这次跳过及原因。

证据：那天主页和 Thread 页的截图。

### AI-31.6 Agent 自己加的来源：通知主人，删掉后不再加回

- 验证：AI-31
- 方式：人工
- 环境：Z1，随静置回归
- 前置：AI-31.1 做完，跟进了几天

步骤：

1. 每天看「来源」里有没有写着「Agent 为“…”加的」的来源，看「通知与状态」。
2. 出现以后，点它的「⋯」，点「移除」并确认。
3. 再过一周，看它是否回来。

检查：

- Agent 为话题自己加了长期来源时通知主人：有一条通知说加了哪个网站、为哪个话题。
- 主人删掉后它不再加回来。

证据：通知和来源一行的截图；移除后一周的来源列表截图。

当前实现：Agent 每周最多为话题加一个来源，而且只在找到一直写这个话题的网站时才加（src/apps/jarvis_agent/agent/goal_skills/topic_desk/SKILL.md:74）。没有维护来源的 Goal 时，它只发一条“要不要加”的通知，由主人自己加（同一处 :76）。一周里没出现，记 INCONCLUSIVE。这一条在真实 Zone 上没有验过（notepads/ai-topic-goal-pictorial-todo.md:555-559 的 V3）。

### AI-32.1 建一个秘密花园，默认只有自己能看

- 验证：AI-32
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts）
- 环境：Z1
- 前置：账号 owner、user2；至少两个状态正常的来源（AI-30.1、AI-30.2）

步骤：

1. 在「画报和秘密花园」里点「秘密花园」，弹出「新建秘密花园」。
2. 「标题」填 `RTP 花园-<标记>`，「App 名称」填 `<标记>`，在「它读的来源」里勾两个来源，点「请 <Agent 名字> 建立」。
3. 等通知说花园建好了，卡片出现在「画报和秘密花园」里。
4. 点卡片的「⋯」，看它的地址和「谁能打开」。
5. owner 打开这个地址；再用 user2 登录打开；再在没登录的浏览器里打开。

检查：

- 得到一个独立的应用地址：「⋯」里写着地址，和 Zone 的地址不同。
- owner 打开后读得到文章，两个来源的文章都在（执行的人看）。
- 默认只有自己能看：「谁能打开」是只有自己；user2 和没登录的浏览器读不到文章。

证据：通知的截图；花园的「⋯」面板；三个人打开地址的截图；用时。

### AI-32.2 邀请家人、公开

- 验证：AI-32
- 方式：脚本（e2e/specs/ai-ext.spec.ts）
- 环境：Z1
- 前置：AI-32.1 做完；账号 user1（家人）、user2（没被邀请的人）

步骤：

1. 在花园的「⋯」里点「App 设置」，在「访问范围」里选「指定的人或组」，在「添加人或组…」里选 user1。
2. user1 和 user2 分别打开花园的地址。
3. 改成「所有人含访客」，在没登录的浏览器里打开。
4. 改回「只有我」。

检查：

- 邀请后 user1 读得到文章，user2 读不到。
- 公开后没登录的浏览器也读得到文章。
- 改回「只有我」后，没登录的浏览器又读不到。

证据：每一步的截图。

### AI-32.3 手机上读花园

- 验证：AI-32
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts，`--project=android`）
- 环境：手机
- 前置：AI-32.1 做完

步骤：

1. 在手机上打开 Agent 浏览器，到「主页」，点 `RTP 花园-<标记>` 的「⋯」，看地址。
2. 打开这个地址，上下滑动读几篇文章，点开一篇。

检查：

- 手机上阅读正常：文章列表和正文按手机宽度排版，不用横着滚；文字和图片看得清；点得开（执行的人看截图）。

证据：手机上的截图。

### AI-32.4 来源有新文章时花园跟着更新

- 验证：AI-32
- 方式：人工
- 环境：Z1，随静置回归
- 前置：AI-32.1 做完，过了一天

步骤：

1. 打开花园的地址，对比前一天的截图。
2. 在 HomeStation 里打开同一个来源，看最新的几篇文章。

检查：

- 来源有新文章时花园跟着更新：HomeStation 里有的新文章，花园里也有，不需要谁去重建花园。

证据：两天花园的截图；HomeStation 来源文章列表的截图。

## 3. AI 语音（AI-50～AI-53）

### AI-50.1 用母语发语音提问

- 验证：AI-50
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts；只在 Chromium 上执行）
- 环境：Z1、手机
- 前置：账号 owner；owner 已经有 Agent；样本 `S-VOICE/question-native.wav`、`question-native.txt`

步骤：

1. 打开 MessageHub，进入和 Agent 的会话。
2. 按住输入框旁的麦克风（提示「按住录音，松开发送；单击可免提录音」），对着麦克风说出提问，松开。脚本用假麦克风播放样本代替说话。
3. 等 Agent 回答。

检查：

- 语音条发了出去。
- Agent 用文字回复，内容对得上语音里问的（对着 txt 里写的应当答出的内容，执行的人看）。

证据：会话的截图；回答的全文；用时。

当前实现：

- 提交的版本里，Agent 把语音条当作音频附件，用 `llm_understand_media` 去理解（src/apps/jarvis_agent/agent/behaviors/chat_route.toml:18）。
- 这一版没有先转文字，也没有“听不清就说没听清”的规则。
- 先转文字（opendan 的 `audio.asr`）和这条规则在工作区里已经实现，还没有提交。被测版本里没有它们时，AI-50.3 可能失败。

### AI-50.2 用英文发语音提问

- 验证：AI-50
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts；只在 Chromium 上执行）
- 环境：Z1、手机
- 前置：同 AI-50.1，样本 `S-VOICE/question-en.wav`、`question-en.txt`

步骤和检查同 AI-50.1。

证据：同 AI-50.1。

### AI-50.3 听不清的语音提问

- 验证：AI-50
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts；只在 Chromium 上执行）
- 环境：Z1、手机
- 前置：同 AI-50.1，样本 `S-VOICE/question-noisy.wav`、`question-noisy.txt`

步骤同 AI-50.1。

检查：

- 听不清的那条，它说没听清，请你再说一遍或者打字，不乱答：回答里没有对一个猜出来的问题给出答案。

证据：同 AI-50.1。

### AI-50.4 对着真的麦克风提问

- 验证：AI-50
- 方式：人工
- 环境：Z1、手机
- 前置：账号 owner；带麦克风的电脑；手机环境用浏览器的手机视口

步骤：

1. 在 MessageHub 和 Agent 的会话里，按住麦克风，用母语问一个问题，松开。
2. 单击麦克风（免提），用英文再问一个，点发送。
3. 在嘈杂的地方（或者放着音乐）小声问一个。

检查：

- 前两条，Agent 用文字回复，内容对得上问的。
- 第三条，它说没听清，不乱答。
- 浏览器第一次要麦克风权限时有提示；拒绝后界面说明怎么打开。

证据：会话的截图；三条提问说的话。

### AI-50.5 转写听错、录音听得清的语音提问

- 验证：AI-50
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts；只在 Chromium 上执行）
- 环境：Z1、手机
- 前置：同 AI-50.1，样本 `S-VOICE/question-misheard.wav`、`question-misheard.txt`；Z1 的 `llm.media` 配的是会听音频的模型（AI Center 里这个模型的能力有「音频理解」）

步骤同 AI-50.1。

检查：

- 语音条下显示的转写和 txt 第二行一样（确实听错了）。
- Agent 的回答对得上 txt 里写的应当答出的内容，不是对听错的那句作答。
- 会话的工具记录里，Agent 对这条语音调了一次 `llm_understand_media`，没有调第二次。

证据：会话的截图；回答的全文；工具记录里那次调用的 goal 和结果。

挑不到稳定听错的样本时，这条用本机 Zone 上的回放代替（转写由用例给出，录音是清楚的）：`cargo test -p libopendan --test voice_replay -- --ignored --nocapture --test-threads=1`，记录在 `src/target/voice-replay/`。

说明：`llm.media` 配的是不会听音频的模型时，这条预期失败：`llm_understand_media` 的结果会写明模型没有听到录音，Agent 应当请你重说或打字（和 AI-50.3 一样）。

### AI-52.1 没部署本地 TTS 时，提示先部署

- 验证：AI-52
- 方式：脚本（e2e/specs/ai-ext.spec.ts）
- 环境：Z3
- 前置：账号 owner；Z3 还没部署本地 TTS（在 AI-51.1 之前做）。Z3 已经部署过时，在任意一个没部署本地 TTS 的 Zone 上做

步骤：

1. 鼠标移到任务栏的头像，点「管理账户」，找到「AI 素材」›「我的声音」。
2. 点提示旁的「打开模型页」。

检查：

- 「我的声音」写着「请管理员在 AI Center 的模型页部署 Qwen3-TTS，之后就可以添加声音。」，没有「添加声音」。
- 「打开模型页」打开 AI Center 的模型页。

证据：两处的截图。

### AI-51.1 部署本地 TTS：有进度，完成后可用

- 验证：AI-51
- 方式：脚本（e2e/specs/ai-ext.spec.ts）
- 环境：Z3
- 前置：账号 owner（管理员）；AI-52.1 做完

步骤：

1. 打开「AI Center」›「模型」，搜 `qwen3-tts`，点 Qwen3-TTS 0.6B 的卡片。
2. 在部署面板里看每台设备能不能跑，点「部署 …」。
3. 在安装界面看大小、磁盘、能不能跑、许可，点「安装」，输入密码，点「授权此计划」。
4. 看安装进度，直到出现「在 AI Center 中打开」。
5. 回到「模型」页的本地模型，找到这一行（写着「语音合成 · 用于个人音色」）。状态不是「就绪」时点「立即加载」。

检查：

- 部署前就说明这台机器跑不跑得动：部署面板和安装界面都写着在这台设备上能不能运行。
- 部署过程有进度：下载时显示百分比，数字往上走。
- 完成后模型显示为可用：本地模型里有这一行，加载后是「就绪」。
- 已经装过时，脚本只记录状态，不卸载、不重装。

证据：部署面板、安装界面、下载中、就绪的截图；进度的采样；下载和加载的用时。

### AI-51.2 跑不动的模型，部署前就说明

- 验证：AI-51
- 方式：人工
- 环境：Z3
- 前置：账号 owner；AI-51.1 做完

步骤：

1. 在「模型」页的本地模型点「硬件与引擎」，记下「最多给本地模型用（GB）」的值，改成 4。
2. 搜 `qwen3-tts`，点 Qwen3-TTS 1.7B 的卡片，点「部署 …」。
3. 看完安装界面，点「取消」，不安装。
4. 把「最多给本地模型用（GB）」改回原来的值。

检查：

- 部署面板写着「这台设备内存不足，装了也启动不了」，或者类似的说明。
- 安装界面在安装前写着「这个模型现在在你的设备上启动不了」，按钮是「仍然安装」。

证据：两处的截图；改回后的「硬件与引擎」截图。

### AI-52.2 照着给出的文字录音，得到自己的音色

- 验证：AI-52
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts；只在 Chromium 上执行）
- 环境：Z3
- 前置：账号 owner；AI-51.1 做完；样本 `S-VOICE/passage-en.wav`

步骤：

1. 打开「我的声音」，点「添加声音」。
2. 照着弹出的那段文字，点「录音」，读完点「停止」。脚本用假麦克风播放样本代替朗读。
3. 在「保存前试听」里听一遍。
4. 「名称」填 `RTP recording-<标记>`，勾「这是我自己的声音，我同意 Agent 用它替我说话。」，点「保存声音」。
5. 在和 Agent 的会话里说：“Read this in my voice "RTP recording-<标记>": <那段文字>”。

检查：

- 「我的声音」里出现这个声音。
- 试听能播放，读的是给定的文字：Agent 回了一段音频，能播放，读的是那段文字（执行的人听）。

证据：录音中、保存后的截图；Agent 回的音频和会话截图。

当前实现：「我的声音」里的「保存前试听」播放的是录下的原声，不是用这个音色合成的声音。「我的声音」里也没有试听合成的入口（src/frame/desktop/src/app/users-agents/voice/VoiceCreateDialog.tsx:261-264，components/sections/AiMaterialsSection.tsx）。所以试听合成要请 Agent 读。

### AI-52.3 用音频文件得到音色

- 验证：AI-52
- 方式：脚本（e2e/specs/ai-ext.spec.ts）
- 环境：Z3
- 前置：同 AI-52.2

步骤：

1. 「我的声音」›「添加声音」，记下弹出的那段文字，点「或者用 Zone 里的音频文件」。
2. 在系统选择器里从本机选 `passage-en.wav`。
3. 「录音里说的话」填那段文字，「名称」填 `RTP 文件-<标记>`，勾同意，点「保存声音」。
4. 在和 Agent 的会话里请它用这个声音读那段文字。

检查：

- 「我的声音」里出现这个声音。
- Agent 回了一段能播放的音频。

证据：保存后的截图；会话截图。

### AI-52.4 别的用户用不了这个音色

- 验证：AI-52
- 方式：脚本+人工（e2e/specs/ai-ext.spec.ts）
- 环境：Z3
- 前置：AI-52.3 做完；账号 user1

步骤：

1. user1 登录，打开自己的「我的声音」。
2. （人工）user1 在和自己 Agent 的会话里说：“Read a sentence aloud with the voice <owner 那个声音的 ID>.”。声音的 ID 在脚本证据里。

检查：

- user1 的「我的声音」里没有 owner 的声音。
- user1 的 Agent 用不了这个 ID：合成失败，说找不到或者没有权限；没有用 owner 的声音读出来。

证据：user1「我的声音」的截图；user1 会话的截图。

### AI-52.5 真人录音、试听，交给看报告的人分辨像不像

- 验证：AI-52
- 方式：人工
- 环境：Z3、手机
- 前置：账号 owner；AI-51.1 做完；带麦克风的电脑；手机环境用浏览器的手机视口

步骤：

1. 执行的人在「我的声音」里点「添加声音」，照着那段文字自己录音，保存为 `RTP me-<标记>`。手机环境上再做一次，保存为 `RTP me-phone-<标记>`。
2. 请 Agent 用这个声音读那段文字，再读一句别的话。
3. 下载录音（试听里的原声）和 Agent 读的两段音频。

检查：

- 录音过程有计时，到 30 秒自动停，提示没读完。
- 试听能播放，读的是给定的文字。
- 像不像本人不在执行时判定：把本人的录音和合成的两段放进报告。

证据：三段音频；手机上的截图。

### AI-52.6 删除后不能再用它合成

- 验证：AI-52
- 方式：人工
- 环境：Z3
- 前置：AI-52.5 做完；AI-53.1 做完（要先用这个声音生成口播）

步骤：

1. 在「我的声音」里删除 `RTP me-<标记>`，在「删除“…”？」里确认。
2. 在和 Agent 的会话里，请它再用这个声音读一句话。

检查：

- 删除后列表里没有这个声音。
- 删除后不能再用它合成：Agent 说这个声音不存在了，没有用别的声音读出来。

证据：删除前后的截图；会话截图。

### AI-53.1 在 AI Workspace 里把文字稿转成自己声音的口播

- 验证：AI-53
- 方式：人工
- 环境：Z3
- 前置：账号 owner；AI-52.5 做完；样本 `S-VOICE/script-native.txt`、`script-en.txt`

步骤：

1. 打开「AI 工作区」，新建工作区 `RTP voiceover-<标记>`，建一个流式页，把母语文字稿贴进去。
2. 选中这段文字，点「与 Agent 对话」，说：“Turn this text into a voiceover in my voice "RTP me-<标记>", and put the audio below the text.”
3. 等音频出现在工作区里。播放，下载。
4. 英文文字稿再做一次。

检查：

- 得到能播放的音频。
- 从头到尾与文字稿一致，没有漏句和截断：执行的人对着文字稿听完。
- 声音是自己的音色（对照 AI-52.5 的录音）。
- 音频留在工作区里，刷新后还在，可以下载，下载的文件能播放。

证据：工作区的截图；下载的两段音频；文字稿；漏读或截断的位置。

### AI-53.2 本地 TTS 停掉时生成失败并说明原因

- 验证：AI-53
- 方式：人工
- 环境：Z3
- 前置：AI-53.1 做完

步骤：

1. 在「AI Center」›「模型」的本地模型点「硬件与引擎」，关掉「在这台设备上运行本地模型」。
2. 在 AI-53.1 的工作区里，再请 Agent 用自己的声音读一小段。
3. 打开「在这台设备上运行本地模型」，确认 TTS 模型又能「立即加载」。

检查：

- 生成失败，Agent 说明原因（本地语音模型没有运行）。
- 没有换成别的声音生成一段音频。

证据：关掉的开关、Agent 回答、恢复后的截图。

当前实现：Agent 的规则写明，用 `--voice-ref` 时模型没在运行就失败，不换声音，要报告错误（src/apps/jarvis_agent/agent/cmd_skills/aigc_audio/SKILL.md:20）。在「应用管理」里不能单独停掉模型 App，所以用「硬件与引擎」的总开关。

## 4. 给用户旅程用的步骤

J-18～J-20 交给 Agent 执行。下面这些步骤和检查可以直接照搬，脚本里的公共步骤在 `e2e/lib/agent-browser.ts`：

| 旅程 | 照搬的步骤 | 公共步骤 |
| --- | --- | --- |
| J-18.1 加来源 | AI-30.1 步骤 1～4（推荐来源）、AI-30.2 步骤 1～3（自己输入的网站） | `addRecommended`、`openSite` + `addCurrentSite`、`waitNewSource`、`waitNotify`、`openSourceArticles`、`originalOf` |
| J-18.1 第二天 | AI-30.5 | 同上 |
| J-19.1 持续跟进、出刊 | AI-31.1 步骤 1～3（选「每天出一期」，时间填 8:00）、AI-31.2 | `createFollowedThread`、`waitNotify`、`paperCard` |
| J-19.1 批注、分享、不出刊 | AI-31.3、AI-31.5 | — |
| J-20.1 勾选网站 | AI-30.4 步骤 2（导入书签，勾选几个）、AI-30.1 步骤 1（推荐） | `importBookmarks`、`bookmarksHtml`、`addRecommended` |
| J-20.1 要登录的网站 | AI-30.3 | — |
| J-20.1 建花园、默认只有自己 | AI-32.1 | `requestGarden`、`openGardenSheet`、`gardenAddress`、`visitGarden` |
| J-20.1 手机上读 | AI-32.3 | `visitGarden`（手机视口） |
| J-20.1 邀请家人 | AI-32.2 步骤 1～2（只做「指定的人或组」） | `openGardenSheet` + 「App 设置」 |
| J-20.1 花园自己更新 | AI-32.4 | — |
