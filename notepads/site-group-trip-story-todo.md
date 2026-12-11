# 官网故事「四个朋友，一起去京都」落地 TODO

状态：2026-12-11 立项。只核对了源码，没有实施，也没有运行；§8 的问题待 owner 答复。

来源：
- 官网故事 `group-trip`：[scenarios.ts](../../official-webistes/buckyos.ai/src/data/scenarios.ts#L704)，各屏画面定义在同一文件的 L276–L480。故事由市场团队独立设计，官网还没开始宣传，文案可以改。
- 内部场景：[BuckyOS_面向个人宣发的场景.md](BuckyOS_面向个人宣发的场景.md) 场景 20。它的五分钟演示只要求“第二个人用手机打开链接，在其中一站上传照片，组织者刷新后能看到”，比官网故事保守得多。
- owner 2026-12-11 给的设定：典型的两家人出游。四个人里三个人各有自己的 Zone，一个人是某个 Zone 的 local user。

源码基线：buckyos `2da9d484c`。

涉及：
- buckyos：
  - `msg_center`；
  - Agent 侧：`lib_opendan`、`opendan`、`agent_tool`（记忆），`jarvis_agent` 的 behaviors 和 cmd_skills；
  - `aiworkspace`、`nfs_server`（NDM、预览管线）；
  - `desktop`：MessageHub、AI Workspace、Agent 浏览器；
  - `tools/buckyos-agent`。
- buckyos-websdk 的 CLI：`aiws.ts`、`bucket.ts`。
- 官网文案：由市场团队改，本 TODO 只给建议（§6）。

## 0. 设定

| 人 | 身份 | 在群里 | 在工作区里 |
| --- | --- | --- | --- |
| Alice | Zone A 的 owner。群和工作区都建在 A 上，Jarvis 是她的 Agent | 群主 | owner |
| Sam | Zone A 的普通用户（User，不是 Limited），和 Alice 是一家（按 Q1 的建议假设） | 本 Zone 成员 | 本 Zone 账号，不受限 |
| Maya | Zone B 的 owner | 跨 Zone 成员 | External，受限 |
| Tom | Zone C 的 owner，和 Maya 是一家 | 跨 Zone 成员 | External，受限 |

这样四个人正好覆盖三种身份：owner、本 Zone 的普通用户、其他 Zone 的用户。PVE 上的 ssotest 三 Zone 环境可以直接对应：alice 是 Alice，bob 是 Maya，charlie 是 Tom，Sam 是在 alice 上新建的普通用户（§5）。

## 1. 要解决的事

1. 逐屏定下：哪些由产品实现，哪些改文案。故事是市场团队写的；凡是和 owner 已定裁决冲突的地方（§3），不默认改产品，列成问题请 owner 定。
2. 补上缺口，让故事在三个真实 Zone 上用真实模型跑通。
3. 照着故事写一条 DV，跑在 PVE 三 Zone 环境上，记下耗时和费用。

## 2. 逐屏现状

### 2.1 群聊：@Jarvis 排计划（第 1 屏）

故事：群“四月京都”里有四个人和 Jarvis。Maya 说机票订好了；Tom 说想吃一顿怀石，还有他不能吃花生。Alice @Jarvis，让它在工作区里排一个四天的计划。Jarvis 回复“排好了”，附一张工作区卡片，并显示一个“记下了：Tom 对花生过敏”的标记。

已有：
- 群建在 Zone A。Maya、Tom 可以跨 Zone 入群：#760 已在 PVE 上 DV，脚本 27/27、UI 9/9（[#760 TODO](issue-760-cross-zone-group-join-todo.md)）。Sam 是本 Zone 成员。
- Alice 邀请自己的 Agent 时，Agent 自动入群，受 Agent 的 `allow_group` 开关控制（[group_service.rs](../src/frame/msg_center/src/group_service.rs#L876-L937)）。
- 默认只有群主 @ Agent 才触发（[group_trigger.rs](../src/frame/lib_opendan/src/group_trigger.rs#L183)）。不 @ 它的消息只标记已读；下次触发时，最近 20 条作为上下文带上，每条带发送者（[ui.rs](../src/frame/opendan/src/ui.rs#L1256-L1291)）。
- 回复发到群里。本 Zone 成员直接收到，跨 Zone 成员经 group_push 收到。
- 建工作区：群会话把 Alice 的请求交给 `try_analyze_user_intent`，转成一个 Work，Work 用 aiws CLI 建（[groupchat_route.toml](../src/apps/jarvis_agent/agent/behaviors/groupchat_route.toml#L23)）。

缺口：
- **G1 没有工作区卡片。** MessageHub 的卡片渲染只有好友通知、群通知、notify 和换模型提示几种（[conversationSource.tsx](../src/frame/desktop/src/app/messagehub/conversationSource.tsx#L26-L29)），链接只显示成普通链接。
- **G2 Tom 的过敏记不下来，也带不到后面的订餐。**
  - 群聊提示词只许记群主本人的话和 Agent 自己的观察（[groupchat_route.toml](../src/apps/jarvis_agent/agent/behaviors/groupchat_route.toml#L33)）。Tom 说他自己的事，不在可记的范围里。
  - 就算记下了，群会话写的记忆，主体是群 DID；Work 的主体是 owner（[memory/mod.rs](../src/frame/lib_opendan/src/memory/mod.rs#L254-L287)）。一条记忆要求它的主体全部在读者的权限内才可见（[model.rs](../src/frame/agent_tool/src/agent_memory/model.rs#L499)），所以 Alice 的 Work 和浏览器任务都看不到。这是有意的群聊隔离（M-25）。
  - 现在唯一能带过去的路：群会话交给意图分析时，把需要的群上下文写进任务描述。前提是 Tom 那条在最近 20 条之内，而且只对这一次交办有效。
- **G3 聊天里没有“记下了”的标记。** 记忆只在 OpenDAN WebUI 的 Memory 页能看到。
- **G4 显示名。** opendan 给模型的发送者名只取消息的 `from_name`，没有就是 DID（`contact_name` 恒为 None，[ui.rs](../src/frame/opendan/src/ui.rs#L1113)）。跨 Zone 成员的群消息是否带 `from_name` 没有核对；不带的话，Jarvis 看到的是 Tom 的 DID，回复里说不出“Tom”。

验证：Agent 在群里的整条链路，没在真实 Zone 上用真实模型跑过。发布测试的 J-04.1 在 20261206 那一轮是 NOT_RUN。

### 2.2 共享的行程页（第 2 屏左侧）

故事：计划是一个共享的 AI Workspace，大家改的是同一页。页面上有按天的四张日卡（时间、事项、部分带导航）、一张“预订”表和一张便笺，页头显示四个人的头像。

已有：
- Agent 用 aiws CLI 建工作区和页面。`aiws new --canvas` 默认建流式页，`add --richtext` 写富文本，`table set` 写表格（[content.md](../src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/references/content.md#L6)）。日卡可以做成四个富文本块（标题加列表），导航写成 Markdown 链接；预订表用 table 块，便笺用 note 块。不需要 Agent 写 HTML 控件。
- 工作区没有单独配置这个 Agent 时，Agent 按 owner 判权，建出来的工作区归 Alice。
- 授权：Agent 带着 owner 的 `manage`，可以直接用 `acl.members` 把人加进“编辑者”组。成员可以写本 Zone 的用户名，也可以写 DID（[acl.rs](../src/frame/aiworkspace/store/src/acl.rs#L681-L706)）。Sam 这样加进去就够了。Maya 和 Tom 的 DID 也能加进去，但光加进去她们登录不了，见 §2.2.1。例外是联系人组：只能由它的主人本人写进去（同文件 L691–L697），Agent 用不了“Alice 的联系人组”。
- 同步：提交时按字段检测冲突，变化靠 `doc.wait_changes` 长轮询，富文本用 Loro。两个本 Zone 账号同时编辑能收敛，有真实 Zone DV（[aiworkspace.spec.ts](../src/frame/desktop/tests/dv/aiworkspace.spec.ts#L80)）。
- 在场：`presence.heartbeat` 每 10 秒一次，页头头像栈显示名字首字母加色块。
- 手机：自由画布在手机上只读，流式页能改。Agent 默认建的是流式页。

缺口：
- **W1 手册和服务端不一致。** `ws.create_entry` 只接受纯访客入口（[server/src/lib.rs](../src/frame/aiworkspace/server/src/lib.rs#L672)）；带登录方式的入口要用 `ws.issue_share`，只允许 Account 或 External 本人调用（[share.rs](../src/frame/aiworkspace/server/src/share.rs#L9-L17)）。手册 `references/sharing.md` 里的 `entry-add --methods guest,password` 会被拒绝。
- **W2 Jarvis 没法让 Maya、Tom 进来。** 见 §2.2.1。
- **W3 链接是编号，不是名字。** 工作区主机名是 `aiws-<YYMM+4 位>`（[id.rs](../src/frame/aiworkspace/core/src/id.rs#L58-L60)），不会是故事里的 `aiws-kyoto`。改文案即可。

验证：External 身份进入 AIWS 编辑，没有真实 Zone DV。

#### 2.2.1 其他 Zone 的人打开工作区链接

现在唯一能走通的路，是 Alice 本人在工作区的分享面板里发一个带“用已有身份（DID）登录”的定向邀请，链接形如 `/sso/share/inv-…`。DV 也是这么做的（[hybrid-sso-federation.spec.ts](../src/frame/desktop/tests/dv/hybrid-sso-federation.spec.ts#L168-L215)）：
- Maya 打开邀请，回自己的 Zone 证明 DID（`proof_only`），再由 `auth.share.accept` 签发会话（[share_session.rs](../src/frame/control_panel/src/share_session.rs#L279)）。
- 会话的主体是她的 DID，类型 External，收窄为受限，scope 只有 `aiworkspace`（[verify_hub main.rs](../src/kernel/verify_hub/src/main.rs#L2567-L2614)）。会话 15 分钟、刷新 7 天、整体最长 30 天，放在工作区主机的 `buckyos_session_token` Cookie 里。
- 进来以后，她在编辑组里就能改文字，DV 覆盖到 `doc.commit` 和 owner 读回为止。

走不通的路：
- **只把 DID 加进 ACL，不发邀请。** Maya 打开工作区链接会跳到 Zone A 的登录页。那里的 DID 登录不带邀请时，Zone A 上没有账号的 DID 会被拒，原因 `system_login_required`（[verify_hub main.rs](../src/kernel/verify_hub/src/main.rs#L2521-L2527)）。
- **让 Jarvis 发邀请。** CLI 没有提供 `ws.issue_share`（方法标为 `internal`），`ws.create_entry` 只收纯访客入口（W1）。

所以按本设定，Jarvis 能把 Sam 加进来，Maya 和 Tom 要等 Alice 自己去分享面板发邀请。

### 2.3 侧栏里 Tom 问 Jarvis（第 2 屏右侧）

故事：工作区右侧是和 Jarvis 的对话。Tom 问“能把伏见稻荷也排进去吗？”，Jarvis 把它加在第三天傍晚。

已有：侧栏（[JarvisPanel.tsx](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/JarvisPanel.tsx)）是“看页面的人和自己的 Agent”的私聊，每人一个会话（[session.ts](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/session.ts#L1-L24)）。Alice 和 Jarvis 在侧栏对话，有真实 Zone DV（[aiworkspace.jarvis.spec.ts](../src/frame/desktop/tests/dv/aiworkspace.jarvis.spec.ts#L86)）。

缺口：
- Tom 是 External。侧栏入口对访客和受限会话隐藏（[open.ts](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/open.ts#L20-L22)）。
- Sam 能打开侧栏，但对面是 Sam 自己的 Agent（普通用户可以建 Agent，[agent_mgr.rs](../src/frame/control_panel/src/agent_mgr.rs#L2705-L2714)），不是 Jarvis。Sam 的 Agent 按 Sam 判权，Sam 是编辑者，就能改这一页。
- Tom 在群里 @Jarvis 也不行：
  - 默认只响应群主。触发条件可以改成 `everyone`，但这是 Agent 级的设置，对所有群生效，而且 Desktop 没有界面，只能调 `agent.update`。
  - 就算触发了，提示词也禁止为非群主成员建 Work 或改任何东西（[groupchat_route.toml](../src/apps/jarvis_agent/agent/behaviors/groupchat_route.toml#L21)）。

### 2.4 Agent 浏览器订餐（第 3 屏）

故事：餐厅的网站只有日文。Agent 在 Agent 浏览器里填预约表单（状态：正在填写过敏信息：Tom，花生），确认之前先给你过目。事实栏写“付款和登录仍由你来”。之后预订表那一行变成“Jarvis 已订”。

已有：
- `agent-browser` 命令（`open / snapshot / run / handover …`）能打开任意网站、读页面、用 Playwright 填表；浏览器带 Noto CJK 字体。Linux 默认是有窗口的浏览器，主人在 Desktop 或手机 App 的 Agent 浏览器里能实时看。
- 11-15 有真实模型 DV：填表提交、用 `ask_user` 问缺的字段、密码由主人接手（[agent-runtime-browser-todo.md](agent-runtime-browser-todo.md)）。
- 登录：手册禁止 Agent 读写密码框，交给主人（[browser/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/browser/SKILL.md#L21)）。
- 回写预订表：`buckyos aiws table set`，以 owner 的权限写。11-12 有脚本 DV，不是模型驱动的。
- 在群里由 Alice 本人 @ 发起，能建 Work；Work 跑在私有 runtime 里，用得到浏览器。

缺口：
- **B1 确认前不给看。** owner 11-14 的裁决 D18 是“提交前不另行确认”（[agent-runtime-browser-todo.md](agent-runtime-browser-todo.md#L90)）。手册写的是 “Submit the completed form and report the site's response”（[browser/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/browser/SKILL.md#L19)）。
- **B2 没有付款交接。** 代码和手册里都没有。手册让 Agent 用 `ask_user` 问缺的信息，卡号可能被问进对话，再由 Agent 代填。
- **B3 群里发起的任务接不上浏览器的“继续”。** 浏览器的任务队列只排浏览器会话自己发起的 Work（[queue.rs](../src/frame/lib_opendan/src/host/queue.rs#L1-L10)）。主人接手后点“让 Jarvis 继续”，“当前任务”为空，只交还页面（[store.ts](../src/frame/desktop/src/app/agent-browser/store/store.ts#L829-L837)），接不回那个 Work。手册自己也写了“在别的对话里，请用户回那里说一声”（[browser/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/browser/SKILL.md#L25)）。
- **B4 `ask_user` 只有文字和选项。** 不能附截图（[ask.ts](../src/tools/buckyos-agent/lib/ask.ts)），通知里也不带 Agent 浏览器的链接。
- **B5 看不到当前步骤。** 状态栏只显示任务标题，显示不了“正在填写过敏信息”这样的当前步骤。
- **B6 过敏信息从哪来。** 见 G2。

验证：没有日文网站或预约表单的 DV；从群里发起、用到浏览器的这条路径也没有 DV。

### 2.5 手机传照片（第 4 屏）

故事：旅途中，每个人用手机把照片传到同一个工作区的“照片”页。共 214 张，来自四个人，能看出是谁传的；页面上有一条“Sam 正在传竹林那天的 38 张照片…”。

已有：
- 目录块（`buckyos.dir`）有列表和缩略图网格两种视图，“添加”可以选 Zone 里的文件或本设备的文件，能触屏操作。上传时每个文件一个提交，并发 2，可以取消（[uploads.ts](../src/frame/desktop/src/app/aiworkspace/ui/directory/uploads.ts)）。单张图片不超过 32 MiB，音视频不超过 2 GiB。
- 存储：浏览器经 NDM 上传，再用 `asset.import_object` 绑进 owner（Alice）的 assets 桶，占的是 Zone A 的空间。
- 缩略图：预览管线有 320/640/1280/2048 四档派生图；HEIC 由 nfs_server 处理（[heif.rs](../src/frame/nfs_server/src/preview/heif.rs)）。
- Sam 是本 Zone 账号，NDM 认他的会话，应该能上传。这是推断：桌面“从本设备上传”有 e2e，手机上只测了“从 Zone 添加”。

缺口：
- **P1 Maya、Tom 传不了照片，大图看不到缩略图。** 见 §2.5.1。四个人里两个传不了，这一屏不成立。
- **P2 没有上传者署名。** 目录成员只记 `object_id`、`media_type`、`size`，界面不显示谁传的，只有工作日志里有。故事里的“来自我们四个人”和头像都要靠它。
- **P3 上传进度不广播。** “Sam 正在传 38 张”只有 Sam 自己看得到；别人要等每张传完、长轮询拿到变化后才看到。
- **P4 手机上没测过。** 手机上“从本设备上传”没有 e2e；真实 Zone 的手机 DV 只测了只读打开。

#### 2.5.1 其他 Zone 的人上传和看缩略图

Maya 和 Tom 传不了照片，大图也看不到缩略图（代码确认，未实测）：
- 文件服务（nfs_server 的 NDM 和 NFSP）只认非受限会话。`verify_trusted_session_token` 对受限会话，除非目标就是本 App，一律拒绝（[runtime.rs](../src/kernel/buckyos-api/src/runtime.rs#L1934-L1948)）；nfs_server 是内核服务，这个例外永远不成立，所以 External 的会话在 NDM 这一步就是 401（[ndm/mod.rs](../src/frame/nfs_server/src/ndm/mod.rs#L131-L155)）。
- 上传：External 的 DID 带冒号，通不过桶名校验，`ownBucket` 返回空，于是直接 tus `POST /ndm/v1/uploads`，得到 401。`asset.import_object` 本身接受 External（有 append / update / structure 任一能力即可），但带 `obj_id` 时会先用调用者自己的会话去 NDM 读对象，同样 401（[server/src/lib.rs](../src/frame/aiworkspace/server/src/lib.rs#L1012-L1025)）。
- 缩略图：工作区服务的 `asset.grant_preview` 能为她授权，但浏览器再带她的会话去 NFSP 取派生档时被拒。大于 256 KiB 的图、HEIC、内嵌视频的派生档会显示出错，不会退回原图（推断，`components/preview/thumbnail.ts`）。
- 能用的：原图经工作区自己的 asset 路由能读；视频用 `asset.stream_url` 拿到的 `/stream/<token>` 不需要会话，能播放也能下载原片（[stream.rs](../src/frame/aiworkspace/server/src/stream.rs#L35-L54)）。

同一个判断也把 Limited 账号挡在文件服务外面，所以 Limited 账号在工作区里也传不了文件。纯访客（`gt_`）同样在 NDM 被拒；访客的缩略图前端直接不请求、用原图代替，表现反而比 External 好。

没有任何 e2e 或 DV 覆盖 External 上传或派生档：工作区的上传用例全用本 Zone 账号，联邦登录的 DV 只测了文字编辑。

### 2.6 剪短片（第 5 屏和结果）

故事：Alice 在侧栏让 Jarvis 把大家的照片和视频剪成两分钟的短片，轻快一点，最后停在千本鸟居。Jarvis 先说“我会挑最清楚的，跳过差不多重复的”，然后交付：2 分 04 秒，用了 52 张照片和 6 段视频，按拍摄顺序排。视频块放在照片页上，每个人都能看、能下载。事实栏写：用你们拍的照片和视频剪辑而成；要凭空生成新画面，需要在 AI Center 里接入视频模型。

已有：
- Alice 是 owner，侧栏可用。侧栏先回一句、再交给 Work、Work 结束后转述结果的两段式（[chat_route.toml](../src/apps/jarvis_agent/agent/behaviors/chat_route.toml#L21)），正好对应故事里的两句话。
- 读素材：`aiws ls --type asset` 加 `aiws read` 拿 `object_id`，`materialize_resource` 取字节。
- 工具：`ffmpeg`、`ffprobe`、`magick` 来自 ext-core 1.3.7；`llm_understand_media` 能认出画面内容（比如鸟居），一次处理一个媒体；FileObject 元数据里有 `captured_at`（来自 EXIF 或 QuickTime）。
- 长任务：shell 命令默认超时 30 分钟、最长 60 分钟，超过等待预算自动转成后台任务。
- 放回工作区：`aiws add <canvas> --asset cyfile:…`；asset 块就地播放（按 Range 读取），预览对话框里可以下载。
- 视频模型：`video.generate` 是必备用途，有 OpenRouter Hailuo 真实生成的 DV。

缺口：
- **F1 规则把“做视频”导向生成。** [work_request_rule.inc](../src/apps/jarvis_agent/agent/behaviors/work_request_rule.inc#L16) 写“Generating a video means `aigc_video` and a successful `video.generate` … a programmatic animation or slideshow is no substitute”；[aigc_video/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/aigc_video/SKILL.md#L15) 要求幻灯片之类的代替品先征得同意并标注。Jarvis 很可能先去找视频模型，或者先问 Alice，不会像故事里那样直接回“好的”。
- **F2 没有“用自己的照片和视频剪片”的手册。** 选清晰的、去掉近似重复、按拍摄时间排、分配时长卡到两分钟、转场、配乐、HEIC 旋转、手机能播的编码，这些都没写。`aigc_video/references/assembly.md` 是“生成镜头加旁白”的分镜流程。
- **F3 选片成本没估过。** 214 张逐张 `llm_understand_media`，按每张 5–10 秒估，约 20–35 分钟（估算，未测）。拼成联系表可以降到十几次调用，这个做法没写进任何手册。
- **F4 大文件进不了工作区。** 手册让 Agent 用 `bucket put` 上传（[content.md](../src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/references/content.md#L48)），上限 32 MiB（[bucket.ts](../src/rootfs/libexec/buckyos-tool/cli/modules/bucket.ts#L166)），两分钟的成片很可能超出。Work 报告的 artifacts 走 `put_file`，没有这个上限（[reports.rs](../src/frame/lib_opendan/src/runner/reports.rs#L723-L727)），但没写进手册。
- **F5 CLI 放进去的视频没有封面和时长。** 这两项是浏览器插入时生成、写进 payload 的（`ui/media/kinds.ts`），CLI 加的视频在画布上显示成“胶片图标 + MP4”。
- **F6 下载规则两处不一致。** 就地播放不给下载（`AssetMedia.tsx` 的 `allowExport={false}`），预览对话框给。目录块里下载要 `export`（[DirectoryEditor.tsx](../src/frame/desktop/src/app/aiworkspace/ui/directory/DirectoryEditor.tsx#L100)），而“编辑者”预设不含 `export`（[presets.ts](../src/frame/desktop/src/app/aiworkspace/ui/sources/presets.ts#L9)），朋友在照片目录里下载原图是灰的。
- **F7 HDR 片段偏色。** ext-core 的 ffmpeg 没有 zscale，iPhone 的 HDR 视频转 SDR 会偏色。
- **F8 没有配乐来源。** 只有 `gen_music`（要配好音乐 Provider），没有自带曲库。故事里没提音乐。

验证：整条链没有 DV。

## 3. 和 owner 已定裁决冲突的地方

| 故事 | 冲突的裁决 | 见 |
| --- | --- | --- |
| 第 3 屏“确认之前先给你过目” | D18：提交前不另行确认（agent-runtime-browser-todo，11-14，“填，先能力再安全”） | B1、Q5 |
| 第 1、3 屏记住 Tom 的过敏、订餐时用上 | 群聊只记群主本人的话；群聊记忆和私人记忆隔离（M-25） | G2、Q4 |
| 第 2 屏 Tom 让 Jarvis 改计划 | 群成员的请求不建 Work、不改任何东西 | §2.3、Q3 |

## 4. 方案

按 §8 的建议写，owner 答复后再修订。

### 4.1 群聊与记忆

- [ ] **T1 MessageHub 的工作区卡片（Q7）。** 消息正文里指向 `aiws-*.<zone>` 的链接，渲染成工作区卡片：标题取链接文字，显示“AI Workspace”和主机名，点开新窗口。纯前端，不取远端数据，跨 Zone 成员的 MessageHub 同样能渲染。Agent 的回复格式不改，手册里让它把工作区写成 `[标题](链接)`。
- [ ] **T2 群里可以记成员说自己的事（Q4）。** [groupchat_route.toml](../src/apps/jarvis_agent/agent/behaviors/groupchat_route.toml#L33) 改为：成员说的、关于他自己、对群里共同的事有用的事实（过敏、饮食、行动不便等），可以记，并写明是谁说的；仍然不记成员关于群主或 Agent 的话。记忆的主体仍是这个群。
- [ ] **T3 群里交办的 Work 能读这个群的记忆（Q4）。** Work 的 `session_caller` 在 `origin.parent_session` 是群会话时，把这个群加进 grants，不加进 subjects：Work 能读这个群的记忆，自己写的记忆仍归 owner。群与群之间、群与 owner 的私聊之间仍然隔离。改动在 [memory/mod.rs](../src/frame/lib_opendan/src/memory/mod.rs#L254-L287)，来源会话已记在 `protocol/config.rs` 的 `parent_session`。

### 4.2 工作区

- [ ] **T4 手册加“和群里的人共享”。** 改 `aiworkspace_template_dev` 手册：
  - 建一个“同行者”组，能力给 `read / append / update / delete / structure / comment / export`；带上 `export`，朋友才能下载照片原图（Q10）。
  - 本 Zone 的群成员，用 `acl.members` 把用户名加进组。
  - 其他 Zone 的群成员，按 T5 发邀请，链接发在群里。
  - 回复里说明谁能编辑。
  - 改掉 `references/sharing.md` 里会被拒绝的 `entry-add --methods guest,password`。
- [ ] **T5 Agent 代 owner 发登录邀请（Q2）。** 现在只有 owner 本人能在分享面板发带 DID 登录的邀请（§2.2.1）。按 Q2 的建议：
  - CLI 增加 `aiws share issue`，调 `ws.issue_share`；
  - `ws.issue_share` 接受“没有单独配置、按 owner 判权”的 Agent，邀请记在 owner 名下，记录里写明是哪个 Agent 发的；
  - 每个其他 Zone 的成员发一个定向邀请（`audience: directed`，收件人是他的 DID），指向“同行者”组。
- [ ] **T6 目录成员记上传者（Q9）。** 成员记录加可选字段 `added_by`；ver0 之后落盘格式只加可选字段，旧数据缺省为空。缩略图网格在每张图角上显示上传者的首字母色块，目录头显示“来自 N 个人”。
- [ ] **T7 受限会话能上传、能取派生档（Q14）。** 让 Maya、Tom（以及 Limited 账号）在工作区里传照片、看缩略图。按 Q14 的建议：
  - NDM 的上传（`/ndm/v1/uploads`）对受限会话开放：只能新建暂存对象，读不到别人的对象。对象能不能进工作区，仍由 `asset.import_object` 按工作区权限判。
  - `import_object` 的 `authorize_object` 不再用调用者的会话去 NDM 读对象，改为核对这个对象是不是该会话刚传的暂存对象。
  - NFSP 的派生档（`repr`）对受限会话开放，范围限于 `bucket.grant_holdings` 已为它记下的对象，工作区的 `asset.grant_preview` 已经在记。
  - 改动在 [runtime.rs](../src/kernel/buckyos-api/src/runtime.rs#L1934-L1948) 的调用方（nfs_server 改用 `verify_session_token_opened`，按方法开放），不改这个函数本身。

### 4.3 Agent 浏览器

- [ ] **T8 对外承诺之前先给主人过目（Q5）。** 改 [browser/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/browser/SKILL.md#L19) 的 Forms 一段：会对第三方产生承诺的提交（预订、下单、付款、对外发消息），填好后先用 `ask_user` 给出摘要（网站、日期、人数、要提交的个人信息）和“确认 / 修改”两个选项，主人确认后再提交；查询类的表单照旧直接提交。不加服务端机制。
- [ ] **T9 付款交给主人（Q6）。** 同一段加一句：不向主人要卡号，不填付款信息；到了付款这一步，用 `handover --reason other --note "付款"` 交给主人。
- [ ] **T10 `ask_user` 的通知带上 Agent 浏览器的链接。** 发问时 Work 正持有浏览器，通知里就带上打开 Agent 浏览器的链接，主人点开能看到填好的表单。T8 的摘要是文字，主人要看页面就靠这个链接。

### 4.4 剪片

- [ ] **T11 规则里分开“剪辑已有素材”和“生成新画面”（Q11）。** 改 [work_request_rule.inc](../src/apps/jarvis_agent/agent/behaviors/work_request_rule.inc#L16) 和 [aigc_video/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/aigc_video/SKILL.md#L15)：用户给了素材、要剪成片，是剪辑，不需要 `video.generate`，也不算代替品；只有要求生成新画面，才走 `aigc_video`。
- [ ] **T12 新手册：用自己的照片和视频剪短片。** 纯文本 cmd_skill，用 ext-core 已有的命令。内容：
  - 取素材：从工作区列出资产并取到本地。
  - 拍摄时间：照片用 `magick identify -format '%[EXIF:DateTimeOriginal]'`，视频用 `ffprobe` 的 `creation_time`；取不到的按上传顺序排。
  - 选片：先用 `magick` 算清晰度（拉普拉斯方差）、用感知哈希去掉近似重复，再把剩下的拼成联系表，交给 `llm_understand_media` 认内容、挑镜头（比如结尾的鸟居）。
  - 时长分配：按目标总长和照片、视频片段数分配；推镜、转场；HEIC 先按旋转信息转正。
  - 配乐：有音乐 Provider 时用 `gen_music`，没有就不配乐，并在交付时说明（Q13）。
  - 输出：H.264 + AAC、`yuv420p`、`+faststart`，手机能直接播。交付时说明用了多少张照片、几段视频、总时长。
- [ ] **T13 成片放进工作区（Q12）。**
  - 手册改为：大文件经 Work 的 artifacts 交付，拿到 `cyfile:` 再 `aiws add --asset`，不用 `bucket put`。
  - 服务端：asset 的 payload 里缺封面和时长时，由预览管线补上，CLI 和 Agent 不用自己生成。

### 4.5 文案

见 §6，交给市场团队。

## 5. DV

环境：PVE 上的 ssotest（VM 300 是 SN；301 alice、302 bob、303 charlie）。12-10 已按 ver0 全新重装，旧状态在快照 `pre_823_20261210`。

准备：
- alice 是 Alice，bob 是 Maya，charlie 是 Tom；在 alice 上建普通用户 sam。
- alice 上建 Agent（Jarvis），配一个真实的 AICC Provider（要能看图）。
- 订餐不碰真实餐厅：在宿主机起一个本地的日文预约页面做 fixture，带过敏一栏、“予約内容を確認する”和最终提交两步，记下提交内容。
- 照片：从 `media_samples` 取约 200 张照片（含 HEIC、竖拍）和 6 段视频（含一段 iPhone HDR），四个人各传一部分。

步骤：
1. Alice 建群，邀请 Jarvis、sam、Maya、Tom；Maya、Tom 在各自的 Zone 上接受。
2. Maya、Tom 各发一条消息（Tom 那条带花生过敏），Alice @Jarvis 排计划。检查：工作区建好；sam 在“同行者”组里；群里有工作区卡片和给 Maya、Tom 的两份邀请；Tom 的过敏被记下。
3. Maya 在 bob 的浏览器里点邀请，用 bob Zone 的身份登录，改一张日卡；sam 用手机视口改另一张。检查：两边互相看得到。
4. Alice 在侧栏转达 Tom 的愿望（Q3 选 a 时），Jarvis 改计划。
5. Alice 在群里 @Jarvis 订 4 月 13 日的怀石。检查：表单里填了 Tom 的花生过敏；提交前 Alice 收到 `ask_user`；确认后才提交；预订表那一行变成“Jarvis 已订”。
6. 四个人从手机视口各传一批照片，Maya、Tom 用第 3 步拿到的会话。检查：四个人都传得上；每张显示上传者；Maya、Tom 也能看缩略图（含 HEIC）。再用一个 Limited 账号传一张，确认 T7 对它也生效。
7. Alice 在侧栏让 Jarvis 剪片。检查：两分钟左右，最后一个镜头是鸟居，按拍摄时间排，HEIC 方向正确；视频块在照片页上，有封面和时长；Maya 能播放和下载。
8. 记下每一步的耗时和 AICC 费用，第 7 步单独记。

## 6. 给市场团队的文案建议

| 位置 | 现在 | 建议 |
| --- | --- | --- |
| 事实栏“朋友们” | 他们用链接在自己的浏览器里打开共享工作区 | Maya 和 Tom 点 Jarvis 发在群里的邀请，用自己 BuckyOS 的身份登录；Sam 用 Alice 电脑上的账号直接打开 |
| 第 1 屏 Jarvis 回复上的记忆标记 | Tom：对花生过敏 | 去掉（Q8）；回复正文里那句“订餐厅时我会记着 Tom 对花生过敏”保留 |
| 第 1 屏卡片地址 | `aiws-kyoto.alice…` | 改成编号形式，比如 `aiws-2704a0b3.alice…`（W3），或者不显示地址 |
| 第 2 屏侧栏 | Tom：能把伏见稻荷也排进去吗？ | Q3 选 a 时改成 Alice：Tom 想去伏见稻荷，能排进去吗？ |
| 第 3 屏说明 | 确认之前先给你过目 | Q5 选 b 或 c 时保留；选 a 时改成“填好后直接提交，再把结果告诉你” |
| 事实栏“在日文网站上预订” | 付款和登录仍由你来 | Q6 做 T9 时保留；不做时改成“登录仍由你来” |
| 第 4 屏便笺 | Sam 正在传竹林那天的 38 张照片… | Sam 刚传了竹林那天的 38 张照片（P3） |

其余文案（短片 2:04、52 张照片 6 段视频、按拍摄顺序、每个人都能看能下载、要生成新画面需要视频模型）在 §4 做完后成立。

## 7. 不做 / 以后再说

- 侧栏对 External 和受限会话开放，和工作区 owner 的 Agent 对话（Q3 的 c）。
- 群成员请 Agent 在自己的权限内改共享给这个群的工作区（Q3 的 b）。
- 上传进度在在场信息里广播（P3）。
- 工作区用名字做主机名（`aiws-kyoto`）。
- 从群里发起的 Work 接上浏览器的“让 Jarvis 继续”（B3）：T8 走 `ask_user`，不需要主人接手，所以本期不做。
- 状态栏显示 Agent 当前步骤（B5）。
- ext-core 的 ffmpeg 加 zscale（F7）。

## 8. 待 owner 答复

**Q1 Sam 是哪个 Zone 的 local user？**
建议：Alice 的 Zone A，和 Alice 是一家。这样故事覆盖 owner、本 Zone 普通用户、其他 Zone 用户三种身份。如果 Sam 是 Maya 或 Tom 那个 Zone 的用户，Sam 在 Alice 的工作区里也是 External，少覆盖一种身份。

答复：

**Q2 Jarvis 怎么让其他 Zone 的朋友进工作区？**
本 Zone 的 Sam 用 `acl.members` 直接加就行。Maya、Tom 光加 DID 登录不了，要有邀请（§2.2.1）。
- a. Jarvis 代 Alice 发定向的 DID 登录邀请（T5）：CLI 加命令，`ws.issue_share` 接受按 owner 判权的 Agent。复用现有的邀请和联邦登录，DV 过的路径。**建议。**
- b. 不让 Agent 发邀请，Jarvis 在群里请 Alice 自己去分享面板发。产品不改，文案要改。
- c. 工作区直接授权给“这个群”：群 DID 作为 ACL 成员，登录时由 Zone A 向 msg_center 核对群成员身份。这是新机制，牵涉 verify_hub 的登录判断。

答复：

**Q3 Tom 想加伏见稻荷，怎么落地？**
- a. 改文案：Tom 在群里说，Alice 在侧栏转给 Jarvis。产品不改。**建议本期。**
- b. 群成员可以请 Agent 改共享给这个群的工作区，Agent 以提问者的权限为上限。要改 [groupchat_route.toml](../src/apps/jarvis_agent/agent/behaviors/groupchat_route.toml#L21) 的规则，再加一个“按提问者封顶”的机制；触发条件也要能按群配置。
- c. 侧栏对 External 开放，对面是工作区 owner 的 Agent。

答复：

**Q4 群成员说的事实，能不能记、能不能带到 Alice 的 Work 里？**
建议 T2 和 T3 都做：群里可以记成员说他自己的事（主体仍是群）；由这个群交办的 Work 能读这个群的记忆。群与群之间、群与私聊之间仍然隔离。这会放宽 M-25。

答复：

**Q5 提交预订之前要不要给主人过目？**
- a. 保持 D18，改文案。
- b. 只改手册（T8），用 `ask_user` 给摘要。不加服务端机制，靠模型遵守。**建议。**
- c. 在 b 之外，再加一个“请核对”的交接理由和对应界面，主人在 Agent 浏览器里看着页面点确认。

答复：

**Q6 付款要不要交给主人？**
建议做 T9（手册加一句），文案保留“付款和登录仍由你来”。这样也避免卡号被问进对话。

答复：

**Q7 工作区卡片怎么做？**
建议 T1：前端识别 `aiws-*` 链接，渲染成卡片。另一种做法是给 Agent 的回复格式加卡片字段，要改回复格式和所有渲染端。

答复：

**Q8 聊天里的“记下了”标记要不要做？**
建议本期不做，文案去掉这个标记。

答复：

**Q9 照片要不要显示上传者？**
建议做 T6：目录成员加可选字段 `added_by`。不做的话，故事里的“来自我们四个人”和每张照片的头像都要从文案里去掉。

答复：

**Q10 朋友们能不能下载照片原图？**
建议 T4 给“同行者”组带上 `export`，“编辑者”预设不改。

答复：

**Q11 剪辑已有素材，是否不受“视频必须走 video.generate”的约束？**
建议做 T11：剪辑和生成分开，剪辑不需要征得同意，也不算代替品。

答复：

**Q12 成片怎么进工作区？**
建议 T13：手册改走 Work 的 artifacts；封面和时长由服务端补。

答复：

**Q13 短片要不要配乐？**
建议有音乐 Provider 时配，没有就不配，并在交付时说明。文案里不提音乐。

答复：

**Q14 其他 Zone 的人（和 Limited 账号）在工作区里传文件，怎么放开？**
现在文件服务一律拒绝受限会话（§2.5.1），所以 Maya、Tom、Limited 账号都传不了，大图也看不到缩略图。
- a. 文件服务按方法对受限会话开放：上传只能新建暂存对象，派生档只限已授权的对象；对象进不进工作区仍由工作区判（T7）。一处改动，Limited 账号也一起解决。**建议。**
- b. 由工作区服务代收上传、代取派生档。文件服务不动，但工作区要自己实现断点续传和派生档转发。
- c. 不放开，文案改成只有 Alice 和 Sam 传照片。

答复：
