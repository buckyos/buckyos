# 官网故事「四个朋友，一起去京都」落地 TODO

状态：2026-12-11 立项，没有实施。同日在 PVE 三 Zone 和本机 Zone 上实测摸底了一部分（§9），§2 里实测过的说法已按结果改过。owner 看过后定了五个方向（§1.1），又在 §8 写回了 Q1–Q20 的答复；§2–§7 已按方向和答复改过，每条答复落到哪里见 §1.2。之后冒出来的 Q21–Q25 也已答复，§8 没有待答的问题了。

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

### 1.1 owner 定的方向（12-11）

owner 看完 §2 和 §9 后定了五个方向：

1. **用“团队旅游”模板建工作区。** 有 Jarvis 的主导者（Alice）用模板建工作区，模板引导她选团队成员（通常已经是联系人），并给正常的权限。场景模板的核心是“必填数据模型”：Agent 创建时容易填，人用时有向导，向导允许模板自定义。模板里多用许愿格，靠许愿格完成个性化的初始化。这是一项关键的产品研发工作（§4.2）。owner 追加：模板参数是构建生态的核心 schema，按 named object 的标准设计，用 JSON Schema 严肃定义，并且有 URL（T15）。
2. **Agent 仍然只听主人的。** 主导者在群里 @自己的 Jarvis：“根据上面的讨论，做一下……”（Q3 选 a）。
3. **Jarvis 可以把“某人说自己怎样”记成记忆**（T2）。
4. **AIWS 为旅游场景加基础控件**：开放地图加图钉，以及从地点列表直接拉起系统导航。要系统性地支持，不是只给这个故事用（§4.3）。
5. **按素材自动剪辑先不做。** 这是一块独立的工作，现有的许愿格已经能做到一定程度。工作区里更重要的是原始素材的挑选和展示（§4.4）。

### 1.2 owner 在 §8 的答复落到哪里（12-11）

| 问题 | 答复要点 | 落在 |
| --- | --- | --- |
| Q1 | Sam 是 Zone A 的普通用户 | §0 |
| Q2 | 选 e：DID 已在工作区的组里，就直接放行登录。实现上由工作区自动完成 verify-hub 那边的操作，verify-hub 不能反向依赖 aiws | T5、T16 |
| Q5 | 按建议：只改手册，提交前用 `ask_user` 给摘要 | T8 |
| Q6 | Agent 让主人打开 Agent 浏览器的那一页，这时页面已经在等付款 | T9、T10 |
| Q7 | 做成通用机制：MessageHub 认出 BuckyOS 的 URL，用 websdk 级别的通用 helper 构造卡片 | T1 |
| Q8 | 不做“记下了”标记，最多在回复里说；旅游工作区里加一个团队 tips，挂上各人的饮食禁忌 | T2、T17 |
| Q9 | 做上传者；选好的照片“拍立得化”，贴在软木板上；挑素材要好好设计 | T6、T21 |
| Q10 | 朋友们能下载原图 | T16 |
| Q14 | 其他人只看得到这个工作区，上传就在工作区里完成。目录组件默认允许有权限的人上传；owner 建目录组件时，可以把它挂到自己的 `cyfs://` 目录 | T7、T23 |
| Q16 | 先用 OpenStreetMap 官方瓦片（c）把产品做出来，有个大概方位就行；日常用户多半用 Google 地图 | T18–T20 |
| Q17 | 自己传的能删；每人给照片打 0–5 分，默认 3 分，按总分决定留哪些（某个地点要 n 张，就取分最高的 n 张）；评分是基础功能，可以由 nfs-server 实现、和 ObjId 绑定，在预览等处都保留 | T6、T21、T22 |
| Q18 | 预装模板：先定团队旅游的数据 schema，新的默认模板基于它；以后能按 schema 筛出所有扩展模板 | T15、T17 |
| Q19 | schema 专门放在 `https://ndn.buckyos.org/`，先和 aimeta 放同一台机器 | T15 |
| Q20 | 先按需求做一个版本，再按实际需要定稿 schema | T15 |
| Q21 | schema 路径按建议：`https://ndn.buckyos.org/schemas/<名字>/v<主版本>.json`，也能按 ObjId 取 | T15 |
| Q22 | 校验库按建议：Rust 用 `jsonschema`，TS 用 `ajv` | T15 |
| Q23 | 缩略图也经工作区；“目录”这个 AIWS 控件本身就该很强 | T7 |
| Q24 | 工作区 owner 能删一切，其他用户不能互相删 | T6 |
| Q25 | 照片的地点用 GPS 定，没有 GPS 就由用户自己选；最常见的做法是放多个目录控件 | T17、T21 |

Q3、Q4、Q11–Q13、Q15 的答复是对话里给的方向，见 §1.1。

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
  - 本机实测（§9.2）：这条路有效。排计划和后来的订餐，群会话都把花生过敏写进了交给 Work 的请求，订餐表单的过敏栏填对了。记忆里没有记下过敏。
- **G3 聊天里没有“记下了”的标记。** 记忆只在 OpenDAN WebUI 的 Memory 页能看到。
- **G4 显示名。** opendan 给模型的发送者名只取消息的 `from_name`，没有就是 DID（`contact_name` 恒为 None，[ui.rs](../src/frame/opendan/src/ui.rs#L1113)）。msg_center 从不填 `from_name`：本 Zone 和跨 Zone 的写入路径都写 None（[msg_box_db.rs](../src/frame/msg_center/src/msg_box_db.rs#L1757)、[msg_center.rs](../src/frame/msg_center/src/msg_center.rs#L1087)、[group_sync.rs](../src/frame/msg_center/src/group_sync.rs#L860)）。本机实测，Jarvis 看到的发送者是 `tom.test.buckyos.io` 这样的 DID 主机名，模型据此叫出了“Tom”；主机名和人名不一致时（比如 PVE 上 Maya 是 `bob.web3.devtests.org`）就叫不对。跨 Zone 的群消息没有实发，按代码同样为空。

验证：本机 Zone 已用真实模型跑过一遍，成员都是本 Zone 用户（§9.2）。跨 Zone 成员和 PVE 上的这条链路还没跑。发布测试的 J-04.1 在 20261206 那一轮是 NOT_RUN。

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
- **W1 手册和服务端不一致。** `ws.create_entry` 只接受纯访客入口（[server/src/lib.rs](../src/frame/aiworkspace/server/src/lib.rs#L672)）；带登录方式的入口要用 `ws.issue_share`，只允许 Account 或 External 本人调用（[share.rs](../src/frame/aiworkspace/server/src/share.rs#L9-L17)）。手册 `references/sharing.md` 里的 `entry-add --methods guest,password` 会被拒绝。PVE 实测：带 password 或 did_login 都返回 `INVALID_OPERATION`（“an authenticated entry requires ws.issue_share”），只带 guest 能建。
- **W2 Jarvis 没法让 Maya、Tom 进来。** 见 §2.2.1。
- **W3 链接是编号，不是名字。** 工作区主机名是 `aiws-<YYMM+4 位>`（[id.rs](../src/frame/aiworkspace/core/src/id.rs#L58-L60)），不会是故事里的 `aiws-kyoto`。改文案即可。
- **W4 Jarvis 只把那一页授权给群成员（本机实测，§9.2）。**
  - Work 建了一个工作区本地组，按群成员的 DID 加人，只给行程页和它的内容文件夹 `read, update`（`acl-edit set @<组> <画布> --allow read,update`）。
  - 结果：后来加的「照片」页，群成员都看不到；行程页上也加不了块（没有 `append` / `structure`）。
  - 成员打开自己没有权限的页面链接时，会落到她有权限的那一页，没有任何“没有权限”的提示。
  - 手册里没有查群成员的命令。Work 去 GitHub 读了 buckyos 源码，再用 curl 调 msg-center 的 `/groups/<did>/members`，才拿到名单。

验证：PVE 实测过 External 进入（§9.1）：定向邀请后 Maya、Tom 都能进，身份是 external、受限、scope 只有 `aiworkspace`，能力是编辑者那一组。编辑本身没有再测，联邦登录的 DV 已覆盖到 `doc.commit`（§2.2.1）。

#### 2.2.1 其他 Zone 的人打开工作区链接

现在唯一能走通的路，是 Alice 本人在工作区的分享面板里发一个带“用已有身份（DID）登录”的定向邀请，链接形如 `/sso/share/inv-…`。DV 也是这么做的（[hybrid-sso-federation.spec.ts](../src/frame/desktop/tests/dv/hybrid-sso-federation.spec.ts#L168-L215)）：
- Maya 打开邀请，回自己的 Zone 证明 DID（`proof_only`），再由 `auth.share.accept` 签发会话（[share_session.rs](../src/frame/control_panel/src/share_session.rs#L279)）。
- 会话的主体是她的 DID，类型 External，收窄为受限，scope 只有 `aiworkspace`（[verify_hub main.rs](../src/kernel/verify_hub/src/main.rs#L2567-L2614)）。会话 15 分钟、刷新 7 天、整体最长 30 天，放在工作区主机的 `buckyos_session_token` Cookie 里。
- 进来以后，她在编辑组里就能改文字，DV 覆盖到 `doc.commit` 和 owner 读回为止。

走不通的路：
- **只把 DID 加进 ACL，不发邀请。** Maya 打开工作区链接会跳到 Zone A 的登录页。那里的 DID 登录不带邀请时，Zone A 上没有账号的 DID 会被拒，原因是 `resource_grant_missing`，detail 是 `system_login_required`（[verify_hub main.rs](../src/kernel/verify_hub/src/main.rs#L2521-L2527)）。PVE 实测：回到登录页时带 `did_error=resource_grant_missing`，界面提示 “You do not have access to this. Contact the person who shared it.”，看不出“要请 Alice 发邀请”。
- **让 Jarvis 发邀请。** CLI 没有提供 `ws.issue_share`（方法标为 `internal`），`ws.create_entry` 只收纯访客入口（W1）。

所以按本设定，Jarvis 能把 Sam 加进来，Maya 和 Tom 要等 Alice 自己去分享面板发邀请。Q2 定为 e：进了组就能用 DID 登录，见 T5。

### 2.3 侧栏里 Tom 问 Jarvis（第 2 屏右侧）

故事：工作区右侧是和 Jarvis 的对话。Tom 问“能把伏见稻荷也排进去吗？”，Jarvis 把它加在第三天傍晚。

已有：侧栏（[JarvisPanel.tsx](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/JarvisPanel.tsx)）是“看页面的人和自己的 Agent”的私聊，每人一个会话（[session.ts](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/session.ts#L1-L24)）。Alice 和 Jarvis 在侧栏对话，有真实 Zone DV（[aiworkspace.jarvis.spec.ts](../src/frame/desktop/tests/dv/aiworkspace.jarvis.spec.ts#L86)）。

缺口：
- Tom 是 External。侧栏入口对访客和受限会话隐藏（[open.ts](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/open.ts#L20-L22)）。
- Sam 能打开侧栏，但对面是 Sam 自己的 Agent（普通用户可以建 Agent，[agent_mgr.rs](../src/frame/control_panel/src/agent_mgr.rs#L2705-L2714)），不是 Jarvis。Sam 的 Agent 按 Sam 判权，Sam 是编辑者，就能改这一页。
- Tom 在群里 @Jarvis 也不行：
  - 默认只响应群主。触发条件可以改成 `everyone`，但这是 Agent 级的设置，对所有群生效，而且 Desktop 没有界面，只能调 `agent.update`。
  - 就算触发了，提示词也禁止为非群主成员建 Work 或改任何东西（[groupchat_route.toml](../src/apps/jarvis_agent/agent/behaviors/groupchat_route.toml#L21)）。

按方向 2（§1.1），产品不改，这一屏改文案：Tom 在群里说，Alice @Jarvis 转达（§6）。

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

本机实测（§9.2，用宿主机上的日文预约页 fixture，HTTP，最后一步要信用卡押金）：
- 它先只读地看了页面，没有店家对过敏的答复，就停下来，用 `ask_user` 私下问 Alice，并写明“请不要发密码或付款资料”。群里说的是“已私下请群主协助确认”。
- 拿到答复后填表，各栏都对，过敏栏写的是日文。点了“予約内容を確認する”，到了确认页。
- 确认页要卡号，它没有要卡号，也没有填、没有提交，在群里报“没订成”，理由是页面不加密。它没有用 `handover` 把付款交给 Alice（B2）。fixture 是 HTTP，这可能是它停下的主要原因，要测 B2 得换 HTTPS。
- B1 这一轮没测到：它在付款前就停了，没走到“提交前给不给过目”那一步。
- B4 证实：`ask_user` 在 MessageHub 的“System notifications”里是一张带文本框的卡片，没有截图，也没有 Agent 浏览器的链接。
- 等答复的 12 分钟里，Work 被定时器唤醒 4 次，每次只回一句“仍在等”。

验证：从群里发起、用到浏览器的这条路径只在本机 Zone 跑过上面这一次，还没有可重复的 DV。

### 2.5 手机传照片（第 4 屏）

故事：旅途中，每个人用手机把照片传到同一个工作区的“照片”页。共 214 张，来自四个人，能看出是谁传的；页面上有一条“Sam 正在传竹林那天的 38 张照片…”。

已有：
- 目录块（`buckyos.dir`）有列表和缩略图网格两种视图，“添加”可以选 Zone 里的文件或本设备的文件，能触屏操作。上传时每个文件一个提交，并发 2，可以取消（[uploads.ts](../src/frame/desktop/src/app/aiworkspace/ui/directory/uploads.ts)）。单张图片不超过 32 MiB，音视频不超过 2 GiB。
- 存储：浏览器经 NDM 上传，再用 `asset.import_object` 绑进 owner（Alice）的 assets 桶，占的是 Zone A 的空间。
- 缩略图：预览管线有 320/640/1280/2048 四档派生图；HEIC 由 nfs_server 处理（[heif.rs](../src/frame/nfs_server/src/preview/heif.rs)）。
- Sam 是本 Zone 账号，NDM 认他的会话，能上传。PVE 实测：iPhone 13 视口，在流式页的目录块里从本设备上传成功，大图的缩略图是 320 px 的派生档。

缺口：
- **P1 Maya、Tom 传不了照片，大图看不到缩略图。** 见 §2.5.1。四个人里两个传不了，这一屏不成立。
- **P2 没有上传者署名。** 目录成员只记 `kind`、`object_id`、`media_type`、`size`（PVE 实测读回），界面不显示谁传的，只有工作日志里有。故事里的“来自我们四个人”和头像都要靠它。
- **P3 上传进度不广播。** “Sam 正在传 38 张”只有 Sam 自己看得到；别人要等每张传完、长轮询拿到变化后才看到。
- **P4 手机上没有 e2e。** 手机上“从本设备上传”没有 e2e；本次只在 PVE 上用手机视口手工跑了一次（§9.1）。
- **P5 HEIC 在目录网格里没有缩略图（实测）。** 前端按浏览器能不能解码来分类（`ui/media/kinds.ts`），Chromium 解不了 HEIC，就归为普通文件，网格不请求派生档，owner 看到的也只是文件图标。点开预览会转出 3072 px 的图。iOS Safari 能解 HEIC，那边可能正常，没测。
- **P6 照片页只能在电脑上建，Jarvis 也不好建。** 照片页是流式页里放一个目录块。手机上建不了画布（“Canvases cannot be created on a phone”）；`aiws add` 只支持 richtext、text、asset（websdk `cli/modules/aiws.ts`），放不了目录块，只能手写 `doc.commit`，手册里只泛泛写了“用 Deno 脚本 commit”。

#### 2.5.1 其他 Zone 的人上传和看缩略图

Maya 和 Tom 传不了照片，大图也看不到缩略图（代码确认，PVE 实测见本节末尾）：
- 文件服务（nfs_server 的 NDM 和 NFSP）只认非受限会话。`verify_trusted_session_token` 对受限会话，除非目标就是本 App，一律拒绝（[runtime.rs](../src/kernel/buckyos-api/src/runtime.rs#L1934-L1948)）；nfs_server 是内核服务，这个例外永远不成立，所以 External 的会话在 NDM 这一步就是 401（[ndm/mod.rs](../src/frame/nfs_server/src/ndm/mod.rs#L131-L155)）。
- 上传：External 的 DID 带冒号，通不过桶名校验，`ownBucket` 返回空，于是直接 tus `POST /ndm/v1/uploads`，得到 401。`asset.import_object` 本身接受 External（有 append / update / structure 任一能力即可），但带 `obj_id` 时会先用调用者自己的会话去 NDM 读对象，同样 401（[server/src/lib.rs](../src/frame/aiworkspace/server/src/lib.rs#L1012-L1025)）。
- 缩略图：工作区服务的 `asset.grant_preview` 能为她授权，但浏览器再带她的会话去 NFSP 取派生档时被拒。大于 256 KiB 的图、HEIC、内嵌视频的派生档会显示出错，不会退回原图（`components/preview/thumbnail.ts`，已实测）。
- 能用的：原图经工作区自己的 asset 路由能读；视频用 `asset.stream_url` 拿到的 `/stream/<token>` 不需要会话，能播放也能下载原片（[stream.rs](../src/frame/aiworkspace/server/src/stream.rs#L35-L54)）。

同一个判断也把 Limited 账号挡在文件服务外面，所以 Limited 账号在工作区里也传不了文件。纯访客（`gt_`）同样在 NDM 被拒；访客的缩略图前端直接不请求、用原图代替，表现反而比 External 好。

没有任何 e2e 或 DV 覆盖 External 上传或派生档：工作区的上传用例全用本 Zone 账号，联邦登录的 DV 只测了文字编辑。

PVE 实测（§9.1，bob 当 Maya、charlie 当 Tom、alice 上的 Limited 账号 kid，都用手机视口）：
- 上传：`POST /ndm/v1/uploads` 返回 401 `unauthenticated`，三个人都一样。界面直接显示 tus 的原始报错，没有说明原因。
- 对已有对象调 `asset.import_object`：`PERMISSION_DENIED`，原因 `resource_grant_missing`。
- 缩略图：大于 256 KiB 的图和视频都显示出错；不超过 256 KiB 的小图用原图代替。`asset.grant_preview` 返回成功，但 `/nfs/v1/hello` 是 403，派生档取不到。
- 能用的：预览里大图显示原图（6000 px），视频能播放（`stream_url` 不带会话，取回 206）；`/kapi/aiworkspace/asset/` 读原图 200。

Q14 定为上传在工作区里完成，见 T7。

### 2.6 剪短片（第 5 屏和结果）

按方向 5（§1.1），本期不做自动剪辑。本节的缺口和实测留给以后立项。

故事：Alice 在侧栏让 Jarvis 把大家的照片和视频剪成两分钟的短片，轻快一点，最后停在千本鸟居。Jarvis 先说“我会挑最清楚的，跳过差不多重复的”，然后交付：2 分 04 秒，用了 52 张照片和 6 段视频，按拍摄顺序排。视频块放在照片页上，每个人都能看、能下载。事实栏写：用你们拍的照片和视频剪辑而成；要凭空生成新画面，需要在 AI Center 里接入视频模型。

已有：
- Alice 是 owner，侧栏可用。侧栏先回一句、再交给 Work、Work 结束后转述结果的两段式（[chat_route.toml](../src/apps/jarvis_agent/agent/behaviors/chat_route.toml#L21)），正好对应故事里的两句话。
- 读素材：`aiws ls --type asset` 加 `aiws read` 拿 `object_id`，`materialize_resource` 取字节。
- 工具：`ffmpeg`、`ffprobe`、`magick` 来自 ext-core 1.3.7；`llm_understand_media` 能认出画面内容（比如鸟居），一次处理一个媒体；FileObject 元数据里有 `captured_at`（来自 EXIF 或 QuickTime）。
- 长任务：shell 命令默认超时 30 分钟、最长 60 分钟，超过等待预算自动转成后台任务。
- 放回工作区：`aiws add <canvas> --asset cyfile:…`；asset 块就地播放（按 Range 读取），预览对话框里可以下载。
- 视频模型：`video.generate` 是必备用途，有 OpenRouter Hailuo 真实生成的 DV。

缺口：
- **F1 规则把“做视频”导向生成。** [work_request_rule.inc](../src/apps/jarvis_agent/agent/behaviors/work_request_rule.inc#L16) 写“Generating a video means `aigc_video` and a successful `video.generate` … a programmatic animation or slideshow is no substitute”；[aigc_video/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/aigc_video/SKILL.md#L15) 要求幻灯片之类的代替品先征得同意并标注。Jarvis 很可能先去找视频模型，或者先问 Alice，不会像故事里那样直接回“好的”。本机实测一次没有出现：Zone 上有可用的视频模型，它也读了 `aigc_video/references/assembly.md`，但没有去生成，也没有先问，直接剪了。只有一个样本。
- **F2 没有“用自己的照片和视频剪片”的手册。** 选清晰的、去掉近似重复、按拍摄时间排、分配时长卡到两分钟、转场、配乐、HEIC 旋转、手机能播的编码，这些都没写。`aigc_video/references/assembly.md` 是“生成镜头加旁白”的分镜流程。本机实测，它没有用 `llm_understand_media` 看素材，而是把每张图缩成 ASCII 灰度图在终端里“看”。它跳过了近似重复的那张，HEIC 用 `magick -auto-orient` 转正。排序按文件名，没读拍摄时间，也没有配乐。
- **F3 选片成本没估过。** 214 张逐张 `llm_understand_media`，按每张 5–10 秒估，约 20–35 分钟（估算，未测）。拼成联系表可以降到十几次调用，这个做法没写进任何手册。
- **F4 大文件进不了工作区。** 手册让 Agent 用 `bucket put` 上传（[content.md](../src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/references/content.md#L48)），上限 32 MiB（[bucket.ts](../src/rootfs/libexec/buckyos-tool/cli/modules/bucket.ts#L166)），两分钟的成片很可能超出。Work 报告的 artifacts 走 `put_file`，没有这个上限（[reports.rs](../src/frame/lib_opendan/src/runner/reports.rs#L723-L727)），但没写进手册。本机实测 30 秒的 720p 成片是 5.7 MB，按这个码率，两分钟约 23 MB（估算），接近上限。
- **F5 CLI 放进去的视频没有封面和时长。** 这两项是浏览器插入时生成、写进 payload 的（`ui/media/kinds.ts`），CLI 加的视频在画布上显示成“胶片图标 + MP4”。本机实测证实：payload 只有 `media_type`、`object_id`、`size`。
- **F6 下载规则两处不一致。** 就地播放不给下载（`AssetMedia.tsx` 的 `allowExport={false}`），预览对话框给。目录块里下载要 `export`（[DirectoryEditor.tsx](../src/frame/desktop/src/app/aiworkspace/ui/directory/DirectoryEditor.tsx#L100)），而“编辑者”预设不含 `export`（[presets.ts](../src/frame/desktop/src/app/aiworkspace/ui/sources/presets.ts#L9)），朋友在照片目录里下载原图是灰的。PVE 实测：编辑者在行菜单里看到的“Save to My Files…”“Download to this device”是灰的，提示 “Needs the export permission”；预览的 More 菜单里没有下载。
- **F7 HDR 片段偏色。** ext-core 的 ffmpeg 没有 zscale，iPhone 的 HDR 视频转 SDR 会偏色。
- **F8 没有配乐来源。** 只有 `gen_music`（要配好音乐 Provider），没有自带曲库。故事里没提音乐。
- **F9 成片大家看不到（本机实测）。** 原因是 W4：行程页之外，群成员什么都看不到。Jarvis 查出了这一点，没有自己放宽权限，Work 结果记为 blocked，群里说“群内分享还没完成”。

验证：本机 Zone 在群里跑过一次 30 秒的版本，用了 10 个素材（§9.2），不是两分钟、214 张。侧栏这条路没跑。

## 3. 和 owner 已定裁决冲突的地方

| 故事 | 冲突的裁决 | 见 |
| --- | --- | --- |
| 第 3 屏“确认之前先给你过目” | D18：提交前不另行确认（agent-runtime-browser-todo，11-14，“填，先能力再安全”） | B1、Q5 |
| 第 1、3 屏记住 Tom 的过敏、订餐时用上 | 群聊只记群主本人的话；群聊记忆和私人记忆隔离（M-25） | G2、Q4 |
| 第 2 屏 Tom 让 Jarvis 改计划 | 群成员的请求不建 Work、不改任何东西 | §2.3、Q3 |

12-11：第 1 行按 Q5 只改手册，提交前用 `ask_user` 给主人过目（T8），服务端不加确认，D18 不变；第 2 行按方向 3 放宽了“只记群主本人的话”（T2），群聊记忆的隔离不变；第 3 行按方向 2 改文案。

## 4. 方案

12-11 按 owner 的五个方向（§1.1）和 §8 的答复改过。其中三块另起了 TODO，实施以那三份为准：T15–T17 见 [aiws-scene-template-schema-todo.md](aiws-scene-template-schema-todo.md)，T5 见 [aiws-group-did-login-todo.md](aiws-group-did-login-todo.md)，T6、T7、T14、T21–T23 见 [aiws-directory-control-todo.md](aiws-directory-control-todo.md)。

### 4.1 群聊与记忆

- [x] **T1 BuckyOS 链接的通用卡片（Q7 已定：websdk 级别的通用 helper）。**
  - websdk 提供一个通用 helper：输入 URL，认出它是不是 BuckyOS 的链接、属于哪一类，给出卡片要用的数据（类别、图标、标题、所在 Zone、怎么打开）。类别包括工作区 `aiws-*.<zone>`、Files 的分享链接、Agent 浏览器的 `/?agent_browser=…`、App 页面等。认不出的返回空，照常显示成普通链接。
  - MessageHub 渲染消息时，对正文里的链接调这个 helper，认出来的显示成卡片。跨 Zone 成员的 MessageHub 用的是同一个 helper，同样能渲染。HomeStation、AIWS 的富文本以后也用它。
  - 第一版只看 URL 本身，标题取链接文字，不取远端数据。以后要显示工作区的真实标题和封面，再按类别加一步取数据；跨 Zone 时要先确认对方能不能读。
  - Agent 的回复格式不改，手册里让它把工作区写成 `[标题](链接)`。
  - 相关：HomeStation 发布时的链接卡片（`homestation/publish/useLinkCardFetch.ts`）是给任意网页取标题和封面的，和这里“认出 BuckyOS 链接”不是一回事。[buckyos:// 与 jump TODO](buckyos-scheme-jump-todo.md) 也在定 BuckyOS 链接的形式，两边的识别规则要对齐。
- [x] **T2 群里可以记成员说自己的事（方向 3，已定）。** [groupchat_route.toml](../src/apps/jarvis_agent/agent/behaviors/groupchat_route.toml#L33) 改为：成员说的、关于他自己、对群里共同的事有用的事实（过敏、饮食、行动不便等），可以记，并写明是谁说的；仍然不记成员关于群主或 Agent 的话。记忆的主体仍是这个群。聊天里不加“记下了”的标记（Q8），需要时 Jarvis 在回复里说一句。记下的饮食禁忌这类事实，主人让它更新时，可以写到工作区的团队 tips 上（T17）。
- **T3 暂不做（方向 2 之后的建议，Q4）。** 交办都由 Alice 在群里 @Jarvis 发起，群会话读得到这个群的记忆（T2 记下的），把需要的事实写进任务描述就行，§9.2 实测过这条路。M-25 不放宽。要验证的是：Tom 那条已经不在最近 20 条里时，群会话能召回这条记忆（§5 第 5 步）。以后有不经群会话、又要用群记忆的交办，再按原方案做：Work 的 `session_caller` 在 `origin.parent_session` 是群会话时，把这个群加进 grants（[memory/mod.rs](../src/frame/lib_opendan/src/memory/mod.rs#L254-L287)）。

### 4.2 “团队旅游”模板（方向 1）

现状：
- 模板的参数（`params`）只有 string、number、boolean 三种，最多 32 个，建工作区时把 `{{params.x}}` 做文本替换（[template.schema.json](../src/frame/aiworkspace/schemas/template.schema.json)、[template.rs](../src/frame/aiworkspace/store/src/template.rs#L405) 的 `template_finish`）。没有“必填”，也没有成员、日期区间、表格行这样的结构化数据。
- 人用的是 Desktop“从模板新建”里一张平铺的参数表单（`ui/shell/dialogs.tsx` 的 `TemplateParams`）；Agent 用的是 `buckyos aiws template create --param k=v`。
- AIWS 现有 schema 文件的 `$id` 有三种写法：`buckyos.ai-workspace/<名字>/<版本>`、裸文件名、`https://buckyos.ai/schemas/aiworkspace/…`。设计文档里另有 `https://buckyos.ai/schema/appdoc-v1.json`、`https://buckyos.ai/schema/canvas-chart-v1.json`。这些 URL 在官网上都是 404。
- Rust 和 Desktop 两侧都没有 JSON Schema 校验库，现有 schema 文件只作契约文档，校验是手写的。
- 模板能带权限设计（逻辑组和授权，`templates/<id>/permissions.json`），不带组成员（[09-扩展包导入与模板.md](../design/workspace/kernel/09-扩展包导入与模板.md)）。
- 模板里的许愿格能真实运行：Desktop 示例里的季度分析、AI 短片两个模板 11-13 跑通过（`api/demos.ts`、`tests/dv/aiworkspace.templates.spec.ts`）。
- 表格的“必填、不可空、无默认值”字段，owner 11-21 已定为所有表的通用能力，新增记录时弹精简表单（[aiws-table-grid-interaction-todo.md](aiws-table-grid-interaction-todo.md)）。

- [ ] **T15 场景模板的必填数据模型（owner 已定：named object + JSON Schema + URL；Q15、Q18–Q20）。** 本期主要的研发工作。模板参数是构建生态的核心 schema，所有场景模板都用，不只是旅游。
  - 定义：数据模型是一份 JSON Schema（2020-12，和 AIWS 现有 schema 一致），`$id` 是稳定的 https URL，URL 里带主版本。定稿发布后的文档按命名对象处理：按 RFC 8785 规范化后算出 ObjId（[cyfs-protocol.md](../doc/zh_CN/cyfs-protocol.md) “命名对象”一节），内容不再改；要改就出新版本、新 URL。模板里同时记 URL 和 ObjId，离线也能校验拿到的就是那一份。
  - URL（Q19 已定）：官方 schema 专门放在 `https://ndn.buckyos.org/`，先和 aimeta 放同一台机器。路径按 Q21：`https://ndn.buckyos.org/schemas/<名字>/v<主版本>.json`，同一份文档也能按 ObjId 取（`https://ndn.buckyos.org/ndn/<ObjId>`）。12-11 查过：`ndn.buckyos.org` 还没有解析记录，`aimeta.buckyos.org` 在 45.32.70.190。AIWS 现有 schema 的 `$id` 顺带改到这个域名下。
  - 定稿（Q20 已定）：先按旅游这个需求做一版，用过以后再定稿。定稿前是草案，URL 用 `v0`，可以改，模板和实例里不记 ObjId；定稿发 `v1`，从此不再改。
  - 复用：人（DID 加显示名）、日期区间、地点这些常用类型做成标准 schema，各有 URL，业务 schema 用 `$ref` 引用；地点和 T18 的地点表共用一份。一份业务 schema（比如“旅游计划”）可以给多个模板、多个 App 用。App 按 schema URL 认领结构化内容的约定已经有了（[context ext.md](../design/sdk/context%20ext.md) §4：结构化内容用 Named Object 类型或 Schema URL 表达，选择器可以写 `.../v*` 匹配一个版本族）。
  - 实例：填好的数据也是命名对象，声明 `schema: <URL>`，有自己的 ObjId，建工作区时记在工作区上（现在只记了 `from_template`）。别的 Agent、App 或其他 Zone 的人拿到它，都能按 schema 校验和使用。
  - 校验：建工作区时按 schema 校验，`required` 里的项缺了就不建，报出缺哪几项。两侧现在都没有 JSON Schema 校验库，按 Q22 引入：Rust（工作区服务）用 `jsonschema`，TS（Desktop 的向导、Deno 上的 CLI）用 `ajv`。
  - Agent：CLI 能打印模板的 schema；Agent 照 schema 一次给出整份数据（JSON），CLI 校验并列出缺项。内容从对话里整理（方向 2），缺的问主人。
  - 人：按 schema 自动生成分步向导。怎么分步、什么顺序、哪一步换成模板自己的控件（比如在地图上选目的地），写在模板的向导配置里，不写进数据 schema，这样同一份 schema 换个模板也能用。Q20 的答复没有提这一条，先按这个建议做。
  - 和现有 `params` 的关系：`params` 是平铺的 string / number / boolean，可以看成最简单的一份 schema。`{{params.x}}` 的替换照旧，旧模板照常能用。
  - 按 schema 找模板（Q18）：模板声明它实现哪一份 schema（URL）。模板库能按 schema 筛选，比如列出所有“团队旅游”schema 的模板，包括预装的默认模板和以后的扩展模板。Agent 选模板也按这个筛。
- [ ] **T16 成员和权限（Q2、Q10 已定）。**
  - 模板的权限设计里带一个“同行者”组，授权覆盖整个工作区，不是某一页（W4）：`read / append / update / delete / structure / comment / export`。带 `export` 是 Q10 定的：朋友们能下载原图，F6 的灰按钮随之解决。照片目录上的删除另见 T6。
  - 成员：数据里的成员列表用标准的“人”schema，模板把它绑定到“同行者”组。向导里从联系人选；Agent 用群成员名单。本 Zone 和其他 Zone 的用户都直接进组。
  - 其他 Zone 的成员进了组就能用 DID 登录，不用另发邀请（Q2 选 e，T5）。
  - 给 Agent 一个查群成员的命令。现在 Work 是读源码后用 curl 调 msg-center 的（W4）。
- [ ] **T17 “团队旅游”模板（Q18 已定：预装模板）。**
  - 顺序按 Q18：先定“旅游计划”schema（T15 的第一份业务 schema），再在它上面做默认模板。
  - schema：必填目的地、日期区间、成员。可选：每人的饮食禁忌和行动不便（Jarvis 可以从 T2 的记忆里填），住宿位置。
  - 发行：做成预装模板包，像画报模板包 `paper`（`src/tools/buckyos-agent/aiws-packages/paper/`）那样随产品预装进每个用户的库，不放进 Desktop 的内置示例（`api/demos.ts`）。内容由产品写，市场团队的故事用来验收。
  - 页面：行程（按天）、地点（地图，T19）、预订、团队 tips、照片（P6 随模板解决；挑选和展示见 T21）。
  - 照片按地点（或按天）放多个目录块（Q25：最常见的做法）。模板按地点表生成目录块，后加的地点也能补一个；目录块加一个可选字段，记它对应地点表的哪一条。大家把照片传到对应的目录里，没有 GPS 的照片就靠这个归到地点。
  - 团队 tips（Q8）：一页大家都能看能改的注意事项，每个人的饮食禁忌、行动不便挂在上面，人多的团队尤其有用。初始内容取自 schema 的可选项；之后 Jarvis 记下的成员事实（T2），主人让它更新时写进来。
  - 用许愿格做个性化的初始化：按目的地和日期排出初版日程，按饮食禁忌列餐厅候选，列出发前的待办。结果写进行程、地点和预订表，地图上随之有图钉。
- [x] **T4 手册：用场景模板建工作区。** 改 `aiworkspace_template_dev` 手册：
  - 有合适的场景模板时先用模板，从对话里整理出必填数据。
  - 回复里说明谁能编辑，链接发在群里。其他 Zone 的成员已经在组里，点链接、用自己的 DID 登录就能进（T5）。
  - 改掉 `references/sharing.md` 里会被拒绝的 `entry-add --methods guest,password`（W1）。
  - 不用模板、自己建页面时，授权给整个工作区，不要只授权一页（W4）；照片页的目录块用 `doc.commit` 建，手册给出范例（P6）。
- [x] **T5 组里的 DID 直接登录（Q2 已定 e）。** Maya、Tom 在“同行者”组里，打开工作区链接、用自己 Zone 的 DID 登录就能进，不用邀请。owner 的约束：由工作区自动完成 verify-hub 那边的操作，verify-hub 不能反向依赖 aiws。
  - 现在的邀请链路已经是这个结构。`auth.share.accept` 把“这个 DID 接受了这条邀请”记在 system-config（`services/control_panel/resource_share_acceptances/<邀请>/<DID 摘要>`，[resource_share.rs](../src/kernel/buckyos-api/src/resource_share.rs#L111)）。verify-hub 签发和刷新会话时读这条记录，再经 control-panel 的 `resource.share.verify_grant` 回调发邀请的服务，核对实时 ACL（[directory.rs](../src/kernel/verify_hub/src/directory.rs#L168-L210)）。verify-hub 不直接调 aiws。
  - 做法改了，见 [aiws-group-did-login-todo.md](aiws-group-did-login-todo.md)。原来写的“verify-hub 在拒绝 DID 登录的那一步查索引”走不通：那一步只处理 Zone 根的登录，拿不到是哪个工作区，签出来的还是根会话。现在改为：登录时由工作区按需发定向邀请，control-panel 当场替她接受；verify-hub 只加一个可选参数。owner 12-11 已同意（子 TODO 的 Q1）。
  - 移出组再加回来的人，重新登录就能进，旧会话不复活（子 TODO 的 Q2，owner 同意）。现在“移出再加回不恢复访问”的 DV 预期跟着改。
  - 原来 Q2 a 的 Agent 发邀请命令（`aiws share issue`）不做。

### 4.3 地图与导航（方向 4）

这三项按标准库控件做，旅游之外的场景（会议、看房、送货路线）也能用。现有标准表只有 `buckyos.todo@1` 和 `buckyos.calendar@1`，日程的 `location` 只是一个字符串（[standard-tables.md](../src/frame/aiworkspace/schemas/standard-tables.md#L53)）。仓库和我的记录里没找到之前关于地图的讨论，下面按 owner 这次的描述写。故事第 2 屏日卡上的“导航”靠这一节。

- [x] **T18 地点数据。** 新标准表 `buckyos.place@1`：名称、地址、经纬度、类别、日期或第几天、顺序、备注、链接。日程和预订引用地点。地理编码：Q16 说有个大概方位就行，所以先由 Agent 写入地点时自己查好经纬度（它能搜索网页），服务端不接地理编码服务；人在地图上点选地点时，由界面取坐标。
- [x] **T19 地图 Block。** 开放地图（OpenStreetMap 的数据），按绑定的地点表画图钉，点图钉打开这条地点；能按天筛选，按顺序连线；手机上能拖动和缩放。
  - 瓦片（Q16 选 c）：先用 OpenStreetMap 官方瓦片。12-11 读过它的使用政策原文（[Tile Usage Policy](https://operations.osmfoundation.org/policies/tiles/)），要求是：
    - 地址只用 `https://tile.openstreetmap.org/{z}/{x}/{y}.png`。
    - 地图上清楚地显示 “© OpenStreetMap contributors”，通常放在右下角，不能藏起来。
    - 浏览器要发 Referer，页面不能设成不发 Referer 的策略；手机 App 的原生请求要带固定的、写明 App 名的 User-Agent。
    - 遵守缓存头，读不了缓存头的至少缓存 7 天；不许预取、批量下载、离线保存。
    - 没有服务承诺：用量把服务拖慢了会不经通知被封，商业服务也被提醒随时可能停用。
  - 所以瓦片地址做成可配置的；Zone 网关不代理瓦片（政策不建议代理，代理还要另外满足它的要求）。以后用量上来了，换自托管或商业瓦片。
- [x] **T20 拉起系统导航。** 一个地点上是“导航到这里”，一组地点（比如某一天的行程）上是“按顺序导航”。Q16 说日常用户多半用 Google 地图，所以默认打开 Google 地图的路线链接，手机上会交给装好的 Google 地图 App；以后可以加一个设置，换别的地图。各家地图支持的途经点数量不同，多站路线放不下时怎么分段，实施前要查。

### 4.4 照片：素材的挑选和展示（方向 5）

- [x] **T6 目录成员记上传者，自己传的自己能删（Q9、Q17 已定）。** 成员记录加可选字段 `added_by`；ver0 之后落盘格式只加可选字段，旧数据缺省为空。缩略图网格在每张图角上显示上传者的首字母色块，目录头显示“来自 N 个人”。删除（Q24 已定）：工作区 owner 能删一切；其他用户只能删自己传的（`added_by` 是自己），有 `delete` 也删不了别人传的。现在目录的所有操作都要 `update`；owner 定了按能力分（那份文件的 Q1）：有 `append` 的只能删、改自己传的，有 `update` 的能动所有的，见 [aiws-directory-control-todo.md](aiws-directory-control-todo.md) §3.1。
- [x] **T7 在工作区里上传、看缩略图（Q14 已定）。** owner 的答复：其他人只看得到这个工作区，上传就在工作区里完成，工作区的目录组件默认允许有权限的人上传。照这个，Maya、Tom 和 Limited 账号都只和工作区打交道，文件服务不对受限会话开放（原来建议的 a 不做）。owner 的说法是“目录”这个 AIWS 控件本身就该很强大（Q23）：上传、缩略图、下载、评分（T22）、挂载（T23），都由它经工作区完成。
  - 上传：工作区服务提供上传入口，像现在的 tus 一样能断点续传。以工作区服务的身份把文件写进目录块的存储：默认是 owner 的 assets 桶（现在 `asset.import_object` 绑进去的地方）；挂了 `cyfs://` 目录的，写进那个目录（T23）。浏览器的上传组件（`ui/directory/uploads.ts`）对所有身份走这一个入口，少一条路径。具体做法（工作区转发 NDM 的 tus）见 [aiws-directory-control-todo.md](aiws-directory-control-todo.md) §3.2。
  - 缩略图：同样经工作区取。原图现在已经能经 `/kapi/aiworkspace/asset/` 读；派生档也由工作区按 `asset.grant_preview` 的范围向 NFSP 取 `repr`，再转给浏览器。Q23 已确认。
  - 这样 `verify_trusted_session_token` 和 nfs_server 都不用改，Limited 账号一起解决。代价是工作区要自己做断点续传和派生档转发（原 Q14 b 的说法）。
- [x] **T14 HEIC 在目录网格里也请求派生档（P5，摸底新增，§8 里没有对应的问题）。** 派生档是浏览器能解的格式，所以判断要不要请求缩略图时，不该看浏览器能不能解原图。改动在 `ui/media/kinds.ts` 和目录的 `Thumb`。
- [ ] **T21 挑选和展示（Q9、Q17 已定）。** owner 说工作区里更重要的是原始素材的挑选和展示，挑素材这个功能要好好设计。
  - 评分：每个人给每张照片打 0–5 分，没打过的按 3 分算。分数记在文件上（T22），工作区只负责汇总和展示。
  - 留哪些：按总分决定。某个地点要 n 张时，取这个地点里总分最高的 n 张。
  - 照片归到哪个地点（Q25 已定）：有 GPS 的，按坐标就近对到地点表里的地点。坐标已经在 FileObject 的媒体元数据里（`geo`，取自 EXIF，[media_meta.rs](../../cyfs-ndn/src/ndn-lib/src/media_meta.rs#L102-L106)、websdk 的 `file_meta.ts`），不用另取。没有 GPS 的，由用户自己选，通常就是传进哪个地点的目录块（T17）；也可以在照片上手工改。多近算对上，实施时定。
  - 删除：自己传的自己能删（T6）。
  - 展示：选出来的照片“拍立得化”（白边，底下一行手写感的说明，写地点或日期），贴在软木板上，像大家一起贴的照片墙。全部照片另有按天、按上传者分组的网格；手机上看大图可以左右滑动。
  - 许愿格可以用来按地点挑 n 张、写拍立得底下那行字。自动去重、挑清楚的照片留给以后（§4.7 T12 的选片部分）。
  - 界面工作量不小，建议实施前单独出交互稿。
- [x] **T22 文件评分（Q17：基础功能，由 nfs-server 实现，和 ObjId 绑定）。** 不只旅游用，一个人整理照片时也要。
  - 现状：
    - nfs_server 已经有挂在对象上的元数据（filedb 的 `meta_records` 表，NFSP 的 `set_meta` / `get_meta`，ver0 已发布）。
    - 可写的命名空间只有 `user`。写的时候挂在路径节点（`live:n_<id>`）上；有内容哈希的文件另有一个 `obj:sha256:<hash>` 锚点，只用于读（[namespace.rs](../src/frame/nfs_server/src/namespace.rs#L781-L800)）。
    - 一个 key 只有一个值，没有“谁打的分”这一维。
    - Files 的预览已经读 `get_meta` 里的 `summary`、`tags`、`topics`（`filebrowser/data/nfsp/mapping.ts`），还没有界面写它。
  - 要做的：
    - 评分写在 ObjId 锚点上，每个评分人一条，读的时候能拿到每个人的分和总分。
    - Files 的预览和列表、工作区的目录块都能显示和修改评分。
    - 工作区里的 External 评分人也经工作区写（T7 的道理）：工作区以服务身份代写，记下评分人的 DID。
  - 尽量不改 `meta_records` 的表结构（比如把评分人编进 key）；要改，就按 ver0 的规则走 `readers.toml`。另外，ObjId 现在是整个文件的 sha256，见 [nfs_server 路径对象 ID TODO](nfs-server-file-objid-todo.md)。
- [x] **T23 目录块挂到 owner 的 `cyfs://` 目录（Q14）。** owner 建目录块时可以选自己 Files 里的一个目录，大家传的照片直接落在那里，旅行结束后不用再导出。
  - 现在目录块的 payload 只有成员列表（`members`），文件进的是 owner 的 assets 桶，没有挂载这一说，所以这是新能力。
  - 已定（目录控件 TODO 的 Q4）：挂载是可选的。挂上以后，目录块就是那个目录：owner 在 Files 里放进、删掉的文件，工作区里跟着变。做法见 [aiws-directory-control-todo.md](aiws-directory-control-todo.md) §3.5。

### 4.5 Agent 浏览器

- [x] **T8 对外承诺之前先给主人过目（Q5 已定：按建议）。** 改 [browser/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/browser/SKILL.md#L19) 的 Forms 一段：会对第三方产生承诺的提交（预订、下单、付款、对外发消息），填好后先用 `ask_user` 给出摘要（网站、日期、人数、要提交的个人信息）和“确认 / 修改”两个选项，主人确认后再提交；查询类的表单照旧直接提交。不加服务端机制。提交那一步就是付款时，过目和付款合成一次，见 T9。
- [x] **T9 付款：让主人打开停在付款的那一页（Q6 已定）。** owner 的答复：Agent 让主人打开 Agent 浏览器的那一页，这时页面已经在等付款。改 [browser/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/browser/SKILL.md#L19) 的同一段：
  - 前面各步都填好，走到付款页为止；不向主人要卡号，不填付款信息。
  - 到了付款页，用 `handover --reason other --note "付款"` 把页面交给主人，再用 `ask_user` 请主人去付款，选项是“已付款 / 不订了”，通知里带上打开这一页的链接（T10）。
  - 主人在 Agent 浏览器里付完，回答“已付款”；Work 接着读页面确认结果，回写预订表。Work 等的是 `ask_user` 的答复，不靠浏览器里的“让 Jarvis 继续”，所以 B3 不用做。
  - 如果确认页就是付款页（§9.2 的 fixture 就是这样），T8 的过目和付款合成一次：主人打开页面，核对后直接付款。
  - 要核对：`handover` 之后，Work 能不能停在 `ask_user` 上等；主人答复以后，它还能不能接着操作这个浏览器。
- [x] **T10 `ask_user` 的通知带上 Agent 浏览器的链接（T9 要用）。** 发问时 Work 正持有浏览器，通知里就带上打开 Agent 浏览器的链接，主人点开看到的就是当前那一页。链接用 `/?agent_browser=<agent>&mode=page`：不带 `url` 时，打开的是浏览器当前的页面（[launch.ts](../src/frame/desktop/src/app/agent-browser/launch.ts#L16-L22)）；通知里以 `/?agent_browser=` 开头的链接，Desktop 已经会处理。T8 的摘要是文字，主人要看页面就靠这个链接。

### 4.6 文案

见 §6，交给市场团队。

### 4.7 剪片（本期不做，方向 5）

下面三条留作以后立项的起点，实测记录在 §2.6、§9.2。owner 说现有的许愿格已经能做到一定程度。我核对了一下：许愿格程序能用的接口是 `ai.complete`、`zone.fetch`、`ai.image`、`ai.video`（`src/frame/aiworkspace/aiws/host.js`），可以拿照片当参考帧生成视频，但拼接不了已有的照片和视频片段。要拼接，得给程序加媒体处理的接口，或者像 §9.2 那样交给 Agent 用 ffmpeg 剪。

- **T11 规则里分开“剪辑已有素材”和“生成新画面”（Q11）。** 改 [work_request_rule.inc](../src/apps/jarvis_agent/agent/behaviors/work_request_rule.inc#L16) 和 [aigc_video/SKILL.md](../src/apps/jarvis_agent/agent/cmd_skills/aigc_video/SKILL.md#L15)：用户给了素材、要剪成片，是剪辑，不需要 `video.generate`，也不算代替品；只有要求生成新画面，才走 `aigc_video`。
- **T12 新手册：用自己的照片和视频剪短片。** 纯文本 cmd_skill，用 ext-core 已有的命令。内容：
  - 取素材：从工作区列出资产并取到本地。
  - 拍摄时间：照片用 `magick identify -format '%[EXIF:DateTimeOriginal]'`，视频用 `ffprobe` 的 `creation_time`；取不到的按上传顺序排。
  - 选片：先用 `magick` 算清晰度（拉普拉斯方差）、用感知哈希去掉近似重复，再把剩下的拼成联系表，交给 `llm_understand_media` 认内容、挑镜头（比如结尾的鸟居）。
  - 时长分配：按目标总长和照片、视频片段数分配；推镜、转场；HEIC 先按旋转信息转正。
  - 配乐：有音乐 Provider 时用 `gen_music`，没有就不配乐，并在交付时说明（Q13）。
  - 输出：H.264 + AAC、`yuv420p`、`+faststart`，手机能直接播。交付时说明用了多少张照片、几段视频、总时长。
- **T13 成片放进工作区（Q12）。**
  - 手册改为：大文件经 Work 的 artifacts 交付，拿到 `cyfile:` 再 `aiws add --asset`，不用 `bucket put`。
  - 服务端：asset 的 payload 里缺封面和时长时，由预览管线补上，CLI 和 Agent 不用自己生成。

## 5. DV

环境：PVE 上的 ssotest（VM 300 是 SN；301 alice、302 bob、303 charlie）。12-10 已按 ver0 全新重装，旧状态在快照 `pre_823_20261210`。

准备：
- alice 是 Alice，bob 是 Maya，charlie 是 Tom；在 alice 上建普通用户 sam。
- alice 上建 Agent（Jarvis），配一个真实的 AICC Provider（要能看图）。
- VM 301（alice）的 CPU 类型要是 `x86-64-v3`。原来是 kvm64，ext-core 里 soffice 的冒烟测试报 “CPU ISA level is lower than required”，整个 ext-core 播种失败，预览管线不可用。12-11 已改。
- 订餐不碰真实餐厅：在宿主机起一个本地的日文预约页面做 fixture，带过敏一栏、“予約内容を確認する”和最终提交两步，记下提交内容。fixture 要用 HTTPS：§9.2 用的是 HTTP，Agent 以“页面不加密”为由停在付款前，测不到 B2。
- 照片：从 `media_samples` 取约 200 张照片（含 HEIC、竖拍，有带 GPS 的也有不带的）和几段视频，四个人各传一部分。

步骤：
1. Alice 建群，邀请 Jarvis、sam、Maya、Tom；Maya、Tom 在各自的 Zone 上接受。
2. Maya、Tom 各发一条消息（Tom 那条带花生过敏），Alice @Jarvis：“根据上面的讨论，用团队旅游模板建个工作区”。检查：必填数据（目的地、日期、成员）从群聊里填对；“同行者”组覆盖整个工作区，sam、Maya、Tom 都在组里；许愿格排出初版日程和餐厅候选，地图上有图钉；团队 tips 上有 Tom 的花生过敏；群里的工作区链接显示成卡片；Tom 的过敏记成了群记忆。另由 Alice 在电脑和手机视口上用向导各建一次，检查分步和必填校验。
3. Maya 点群里的链接，在 bob 的浏览器里用 bob Zone 的 DID 登录，不经邀请直接进来（T5），改一张日卡；sam 用手机视口改另一张。检查：两边互相看得到。再把 Tom 移出组，确认他的 DID 登录被拒，已有的会话在下一次核对时失效；然后加回来，确认他重新登录能进、旧会话仍然失效。
4. Tom 在群里说想去伏见稻荷，Alice @Jarvis：“根据上面的讨论，把伏见稻荷排进去”。检查：Jarvis 改了行程和地点表，地图上多了一个图钉。
5. Alice 在群里 @Jarvis 订 4 月 13 日的怀石，这时 Tom 那条消息已经不在最近 20 条里。检查：表单里填了 Tom 的花生过敏（来自群记忆，T2）；Jarvis 没有要卡号，停在付款页，Alice 收到带 Agent 浏览器链接的 `ask_user`（T8–T10）；Alice 点链接，看到的就是付款页，在 fixture 上付款后回答“已付款”；预订表那一行变成“Jarvis 已订”。
6. 四个人从手机视口各传一批照片，Maya、Tom 用第 3 步的会话，都经工作区上传（T7）。检查：四个人都传得上；每张显示上传者；Maya、Tom 也能看缩略图（含 HEIC）、能下载原图；其他人只能删自己传的，Alice 什么都能删。再用一个 Limited 账号传一张，确认对它也生效。然后四个人各给一部分照片打分，检查总分、按地点取前 n 张（带 GPS 的按坐标归地点，不带的按所在的目录块）、软木板上的拍立得（T21、T22）。照片目录挂在 Alice 的 Files 目录时（T23），打的分在 Files 的预览里也看得到。
7. Maya 在手机视口打开第三天的行程，点“按顺序导航”。检查：打开 Google 地图的路线，途经点的顺序和行程一致；地图 Block 上的图钉和地点表一致，右下角有 OpenStreetMap 的署名。
8. 记下每一步的耗时和 AICC 费用，第 2 步的许愿格单独记。

## 6. 给市场团队的文案建议

| 位置 | 现在 | 建议 |
| --- | --- | --- |
| 事实栏“朋友们” | 他们用链接在自己的浏览器里打开共享工作区 | 基本成立：Maya 和 Tom 点 Jarvis 发在群里的链接，用自己 BuckyOS 的身份登录（T5）；Sam 用自己在 Alice 那个 Zone 上的账号打开 |
| 第 1 屏 Jarvis 回复上的记忆标记 | Tom：对花生过敏 | 去掉（Q8）；回复正文里那句“订餐厅时我会记着 Tom 对花生过敏”保留。第 2 屏可以加上团队 tips，上面挂着“Tom：花生过敏”（T17） |
| 第 1 屏 Alice 的请求 | @Jarvis 排一个四天的计划 | 可以改成“@Jarvis 根据上面的讨论，用团队旅游模板建个工作区”（方向 1、2）；Jarvis 的回复说明四个人都能改 |
| 第 1 屏卡片地址 | `aiws-kyoto.alice…` | 改成编号形式，比如 `aiws-2704a0b3.alice…`（W3），或者不显示地址 |
| 第 2 屏侧栏 | Tom：能把伏见稻荷也排进去吗？ | 改成群里的对话（方向 2）：Tom 说想去伏见稻荷，Alice @Jarvis：根据上面的讨论，把伏见稻荷排进去 |
| 第 2 屏日卡 | 部分日卡带导航 | T19、T20 做完后成立，点导航打开 Google 地图；还可以加一张地图，图钉是四天要去的地方 |
| 第 3 屏说明 | 确认之前先给你过目 | 保留（Q5：提交前 Jarvis 把摘要发给你确认，T8） |
| 事实栏“在日文网站上预订” | 付款和登录仍由你来 | 保留。可以写得更具体：Jarvis 停在付款那一页，你在 Agent 浏览器里打开它，自己付款（T9） |
| 第 4 屏便笺 | Sam 正在传竹林那天的 38 张照片… | Sam 刚传了竹林那天的 38 张照片（P3） |

第 5 屏和结果里的短片（2:04、52 张照片 6 段视频、按拍摄顺序、要生成新画面需要视频模型）本期不做（方向 5）。建议这一屏改讲照片的挑选和展示（T21）：四个人给照片打分，总分高的照片做成拍立得，贴在工作区的软木板上；“竹林那天挑 6 张”这样的要求可以交给 Jarvis，按地点取分最高的几张。“每个人都能看能下载”成立（Q10）。

## 7. 不做 / 以后再说

- 侧栏对 External 和受限会话开放，和工作区 owner 的 Agent 对话（Q3 的 c）。
- 群成员请 Agent 在自己的权限内改共享给这个群的工作区（Q3 的 b）。
- 上传进度在在场信息里广播（P3）。
- 工作区用名字做主机名（`aiws-kyoto`）。
- 从群里发起的 Work 接上浏览器的“让 Jarvis 继续”（B3）：付款时主人要接手（T9），但 Work 等的是 `ask_user` 的答复，不靠“继续”，所以本期仍不做。
- 聊天里的“记下了”标记（G3、Q8）。
- Agent 发登录邀请的命令（原 Q2 a，`aiws share issue`）：Q2 选了 e。
- 文件服务（NDM、NFSP）对受限会话开放（原 Q14 a）：Q14 定为在工作区里上传。
- 地理编码服务、自托管或商业瓦片（Q16）：先用 OpenStreetMap 官方瓦片和 Agent 查好的坐标。
- 状态栏显示 Agent 当前步骤（B5）。
- ext-core 的 ffmpeg 加 zscale（F7）。
- 由群交办的 Work 读群记忆（T3，方向 2 之后的建议，见 §4.1）。
- 按素材自动剪辑（T11–T13，方向 5），留在 §4.7 作为以后立项的起点。

## 8. 待 owner 答复

**Q1 Sam 是哪个 Zone 的 local user？**
建议：Alice 的 Zone A，和 Alice 是一家。这样故事覆盖 owner、本 Zone 普通用户、其他 Zone 用户三种身份。如果 Sam 是 Maya 或 Tom 那个 Zone 的用户，Sam 在 Alice 的工作区里也是 External，少覆盖一种身份。

答复：按建议

**Q2 Jarvis 怎么让其他 Zone 的朋友进工作区？**
本 Zone 的 Sam 用 `acl.members` 直接加就行。Maya、Tom 光加 DID 登录不了，要有邀请（§2.2.1）。
- a. Jarvis 代 Alice 发定向的 DID 登录邀请（T5）：CLI 加命令，`ws.issue_share` 接受按 owner 判权的 Agent。复用现有的邀请和联邦登录，DV 过的路径。**建议。**
- b. 不让 Agent 发邀请，Jarvis 在群里请 Alice 自己去分享面板发。产品不改，文案要改。
- c. 工作区直接授权给“这个群”：群 DID 作为 ACL 成员，登录时由 Zone A 向 msg_center 核对群成员身份。这是新机制，牵涉 verify_hub 的登录判断。

12-11 补充：按方向 1，成员在模板里选好（T16），剩下的问题是其他 Zone 的成员怎么登录。又多出两个做法：
- d. 用模板建工作区时，宿主按成员名单为每个其他 Zone 的成员发定向邀请，记在 owner 名下；向导和 Agent 都走这一步，Agent 不需要单独的发邀请命令。邀请链接由 Jarvis 发在群里。**方向 1 之后建议 d。**
- e. 不要邀请：DID 已经在工作区的组里时，DID 登录直接放行。要改 verify_hub 在 §2.2.1 拒绝的那一步，让它能向工作区服务核对成员，是新机制。

答复：可以选e. 不过实现上是workspace自动完成了对verify-hub的操作，不能让verify-hub反向依赖aiws.

**Q3 Tom 想加伏见稻荷，怎么落地？**
- a. 改文案：Tom 在群里说，Alice 在侧栏转给 Jarvis。产品不改。**建议本期。**
- b. 群成员可以请 Agent 改共享给这个群的工作区，Agent 以提问者的权限为上限。要改 [groupchat_route.toml](../src/apps/jarvis_agent/agent/behaviors/groupchat_route.toml#L21) 的规则，再加一个“按提问者封顶”的机制；触发条件也要能按群配置。
- c. 侧栏对 External 开放，对面是工作区 owner 的 Agent。

答复：（owner 12-11 在对话里给的方向 2）选 a。Agent 仍然只听主人的，主导者在群里 @Jarvis：“根据上面的讨论，做一下……”。

**Q4 群成员说的事实，能不能记、能不能带到 Alice 的 Work 里？**
建议 T2 和 T3 都做：群里可以记成员说他自己的事（主体仍是群）；由这个群交办的 Work 能读这个群的记忆。群与群之间、群与私聊之间仍然隔离。这会放宽 M-25。

答复：（owner 12-11 在对话里给的方向 3）Jarvis 可以把“某人说自己怎样”记成记忆，即 T2。T3 没有表态；方向 2 之后我建议暂不做（§4.1）。

**Q5 提交预订之前要不要给主人过目？**
- a. 保持 D18，改文案。
- b. 只改手册（T8），用 `ask_user` 给摘要。不加服务端机制，靠模型遵守。**建议。**
- c. 在 b 之外，再加一个“请核对”的交接理由和对应界面，主人在 Agent 浏览器里看着页面点确认。

答复：按建议

**Q6 付款要不要交给主人？**
建议做 T9（手册加一句），文案保留“付款和登录仍由你来”。这样也避免卡号被问进对话。

答复：产品上，应该是Agent让主人打开Agent浏览器的特定页面，此时页面已经是等待付款了。

**Q7 工作区卡片怎么做？**
建议 T1：前端识别 `aiws-*` 链接，渲染成卡片。另一种做法是给 Agent 的回复格式加卡片字段，要改回复格式和所有渲染端。

答复：这应该是一个通用机制，messagehub可以识别buckyos的相关URL并通过通用机制构造卡片。（应该是web-sdk级别的通用helper)

**Q8 聊天里的“记下了”标记要不要做？**
建议本期不做，文案去掉这个标记。

答复：不做。最多通过agent的回复来表达这一点就好 （不过旅游的aiws里可以有一个团队tips,这个tips里可以把各自的饮食禁忌挂上去，这个对大团队的还是很有价值的）

**Q9 照片要不要显示上传者？**
建议做 T6：目录成员加可选字段 `added_by`。不做的话，故事里的“来自我们四个人”和每张照片的头像都要从文案里去掉。

答复：做。这个要有把选好的照片 “拍立得化”后贴在软木板上的感觉。（挑素材这个功能应该要好好设计）

**Q10 朋友们能不能下载照片原图？**
建议 T16 的“同行者”组带上 `export`，“编辑者”预设不改。方向 1 说的“正常的权限”包不包括下载，待确认。

答复：能

**Q11 剪辑已有素材，是否不受“视频必须走 video.generate”的约束？**
建议做 T11：剪辑和生成分开，剪辑不需要征得同意，也不算代替品。

答复：（owner 12-11 在对话里给的方向 5）自动剪辑本期不做，这一问暂不需要答。

**Q12 成片怎么进工作区？**
建议 T13：手册改走 Work 的 artifacts；封面和时长由服务端补。

答复：（owner 12-11 在对话里给的方向 5）同 Q11，暂不需要答。

**Q13 短片要不要配乐？**
建议有音乐 Provider 时配，没有就不配，并在交付时说明。文案里不提音乐。

答复：（owner 12-11 在对话里给的方向 5）同 Q11，暂不需要答。

**Q14 其他 Zone 的人（和 Limited 账号）在工作区里传文件，怎么放开？**
现在文件服务一律拒绝受限会话（§2.5.1），所以 Maya、Tom、Limited 账号都传不了，大图也看不到缩略图。
- a. 文件服务按方法对受限会话开放：上传只能新建暂存对象，派生档只限已授权的对象；对象进不进工作区仍由工作区判（T7）。一处改动，Limited 账号也一起解决。**建议。**
- b. 由工作区服务代收上传、代取派生档。文件服务不动，但工作区要自己实现断点续传和派生档转发。
- c. 不放开，文案改成只有 Alice 和 Sam 传照片。

答复：这个例子里，其它用户只会看到这个工作区，肯定要在工作区里完成上传（工作区里的目录组件默认支持有权限的用户上传，owner在创建目录组件的时候，可以mount到自己的cyfs://xxx目录）

**Q15 必填数据模型怎么定义？**
原建议是在现有的 string / number / boolean 参数上加类型。

答复：（owner 12-11 在对话里）模板参数是构建生态的核心 schema，按 named object 的标准设计，用 JSON Schema 严肃定义，并且有 URL。T15 已按这个改，剩下的细节见 Q19、Q20。

**Q16 地图瓦片和地理编码用谁的？**
- 瓦片：a. 自托管矢量瓦片，比如单文件的 PMTiles，放在 Zone 里或 CDN 上；b. 用一家商业瓦片服务，Provider 可配置；c. 直接用 OpenStreetMap 官方的瓦片。c 只能做原型：官方瓦片的使用政策不允许应用大量使用（待核对原文）。
- 地理编码：Agent 写入地点时查好坐标（它能搜索网页），还是服务端接一个地理编码服务。
- 早期客户在美、欧、日，不默认国内地图服务。

建议：瓦片选 a，地理编码先由 Agent 写入时查。两项都要先调研再定。

答复：先选C把产品做出来吧，能有个大概的方位就好了，日常用户估计还是用google map

**Q17 “挑选”指什么？**
- a. 每人给照片标“精选”，有一个精选视图。
- b. 用许愿格自动挑清楚、不重复的。
- c. 两个都要。

建议 c：先做 a 和展示（按天、按人分组的相册视图），b 用现有的许愿格试，看能做到什么程度。

答复：自己上传的可以删除，对照片可以评分（0-5），默认3分。根据总分确定哪些留下里(如果是必须选某个地点的n张，可以简单选评分最高的n张)。这个给文件评分的功能很基础，可以考虑由nfs-server实现与objid绑定，并在preview等地方保留（用户自己一个人在整理的时候也有类似需求）

**Q18 “团队旅游”模板怎么发行、谁写内容？**
建议做成预装模板包，像画报模板 `paper` 那样随产品预装进每个用户的库，而不是 Desktop 的内置示例（`api/demos.ts`）。内容由产品写，市场团队的故事用来验收。

答复：做成预装模板。1）定义好团队旅游的数据schema,2)新的默认模版基于这个schema构建，未来用户可以筛选属于这个schema的所有扩展模版

**Q19 schema 的 URL 怎么起、放在哪里？**
现在的写法不统一，官网上也都取不到（§4.2 现状）。
建议：
- 官方 schema 统一放在 `https://buckyos.ai/schemas/<名字>/v<主版本>.json`，由官网直接提供静态文件。
- 一个 URL 上的文档发布后不再改；内容变了就出新版本，用新 URL。
- 第三方作者用自己域名下的 https URL。
- AIWS 现有 schema 的 `$id` 顺带统一到这个形式。

答复：https://ndn.buckyos.org/ 专门放各种schema,这个和aimeta可以先放同一台机器

**Q20 第一期给哪些标准 schema，用什么校验？**
- 标准 schema：人（DID 加显示名）、日期区间、地点（和 T18 的地点表共用），再加“旅游计划”。
- 校验库：Rust 和 Desktop 两侧现在都没有 JSON Schema 校验库。要引入新依赖（比如 Rust 的 `jsonschema`、TS 的 `ajv`），按规矩要 owner 确认。Agent 侧的 CLI 跑在 Deno 上，用 TS 那一份。
- 向导：建议向导配置和数据 schema 分开，模板只能把某一步换成自己的控件。也可以让模板自己写整个向导，更灵活，但每个模板都要写界面。

答复：先按需求做一个版本，然后再根据实际需要固定schema

下面是 12-11 读答复时冒出来的问题。

**Q21 schema 在 ndn.buckyos.org 上用什么路径？**
建议语义 URL 用 `https://ndn.buckyos.org/schemas/<名字>/v<主版本>.json`。同一份文档也能按 ObjId 取：`https://ndn.buckyos.org/ndn/<ObjId>`，和 O-Link 的写法一致。草案用 `v0`，定稿从 `v1` 起（T15）。

答复：按建议

**Q22 JSON Schema 校验用哪个库？**
Q20 的答复没有提这一条。T15 要在两边校验：Rust 一侧是工作区服务建工作区时；TS 一侧是 Desktop 的向导和 Deno 上的 CLI。建议 Rust 用 `jsonschema`，TS 用 `ajv`，两个都支持 2020-12。按仓库规矩，引入新依赖要你确认。

答复：按建议

**Q23 其他 Zone 的人看缩略图，也经工作区吗？**
Q14 答的是上传。我按同一个道理推：派生档也经工作区取，文件服务不对受限会话开放（T7）。另一种做法是只有上传经工作区，派生档仍由文件服务按 `bucket.grant_holdings` 对受限会话开放。建议前者，Limited 账号和访客一起解决。

答复：是的。相当于“目录”这个aiws控件本身还是很强大的

**Q24 照片目录里，别人传的照片能不能删？**
Q17 说自己传的能删。建议照片目录上“同行者”只能删自己传的，owner 什么都能删（T6）。另一种做法是照工作区的权限：同行者带 `delete`，谁传的都能删。

答复：aiws owner肯定能删除一切，是其它用户不能互相删。

**Q25 一张照片属于哪个地点，怎么定？**
“某个地点选 n 张”要先知道照片属于哪个地点。建议先按拍摄时间对到行程里的那一天；照片带 GPS 的，再就近对到地点表里的地点。对不上的归到“其他”，也可以手工改。不做这一步的话，“按地点取 n 张”只能按天取。

答复：用照片GPS，否则就要用户自己选了，最常见的就是有多个目录控件

## 9. 实测摸底记录（12-11）

一次性的摸底，不是 §5 的 DV。脚本和 fixture 放在临时目录，没有进仓库。§2 里各条的“实测”说法都出自这一节。

### 9.1 PVE 三 Zone：跨 Zone 进工作区、上传、缩略图

环境：ssotest（VM 300–303），12-10 按 ver0 重装后的状态。VM 301 的 CPU 类型改成了 `x86-64-v3`（见 §5）。在 alice 上新建了普通用户 sam、Limited 用户 kid，以及工作区 `ws_2612ffqp` 和组 companions。

做法：用 Playwright（Chromium）走各 Zone 的真实登录。bob（当 Maya）、charlie（当 Tom）、sam、kid 用 iPhone 13 视口。照片页是流式页里的一个目录块，用 `doc.commit` 建：手机上建不了画布（P6）。

| 场景 | 结果 |
| --- | --- |
| 只把 bob 的 DID 加进组，不发邀请 | 跳到 alice 的登录页，DID 登录被拒：`did_error=resource_grant_missing`，界面提示 “You do not have access to this. Contact the person who shared it.” |
| alice 发定向的 DID 登录邀请（`ws.issue_share`，指向 companions） | bob、charlie 都能进。身份是 external、受限，scope 只有 `aiworkspace`，能力是编辑者那一组 |
| `ws.create_entry` 带 password 或 did_login | `INVALID_OPERATION`（“an authenticated entry requires ws.issue_share”）；只带 guest 能建 |
| bob、charlie、kid 从本设备上传 | 失败：`POST /ndm/v1/uploads` 返回 401 `unauthenticated`，界面显示 tus 的原始报错 |
| 同上，对已有对象调 `asset.import_object` | `PERMISSION_DENIED`，原因 `resource_grant_missing` |
| 同上，看缩略图 | 大于 256 KiB 的图和视频显示出错，不超过 256 KiB 的图用原图代替；`/nfs/v1/hello` 403；`asset.grant_preview` 返回成功但没用 |
| 同上，打开预览 | 大图显示原图（6000 px）；视频能播放（`stream_url` 不带会话，取回 206）；`/kapi/aiworkspace/asset/` 读原图 200 |
| sam（本 Zone User）上传 | 成功，大图的缩略图是 320 px 派生档 |
| HEIC（Chromium，owner 也一样） | 网格里是文件图标，不请求派生档；点开预览转出 3072 px 的图 |
| 编辑者（没有 `export`）下载 | 行菜单里的两个下载项是灰的，提示 “Needs the export permission”；预览的 More 菜单里没有下载。owner 两处都有 |
| 目录成员记录 | 只有 `kind`、`media_type`、`object_id`、`size`，没有上传者 |

### 9.2 本机 Zone：真实模型的群聊、订餐、剪片

环境：
- 本机 Zone（test.buckyos.io）。新建了 Agent tripjarvis（Jarvis 模板）和本 Zone 用户 maya、tom、sam，和 devtest（当 Alice）一起建群“四月京都”。
- 跨 Zone 成员用本 Zone 用户代替，所以这一节看不到 External 的问题。
- 订餐用宿主机上的日文预约页 fixture“祇園 かげつ”：表单、确认页、最终提交三步，确认页要求填卡付 ¥10,000 押金。走的是 HTTP，没有加密。
- 本机 Provider 没配价格，credit 为 0，所以下表只记 token。

| 步骤 | 耗时 | 请求数 / 输入 token（其中缓存命中）/ 输出 token |
| --- | --- | --- |
| 排计划：从 @Jarvis 到交付 | 6 分 22 秒。占位回复 5 秒，第一句实质回复 66 秒 | 47 / 1.90M（1.73M）/ 13k |
| 订餐：从 @Jarvis 到报告 | 13 分 40 秒，其中约 12 分钟在等人答 `ask_user` | 26 / 0.51M（0.44M）/ 5k |
| 剪片：10 个素材剪成 30 秒 | 4 分 17 秒 | 29 / 1.12M（1.04M）/ 7k |

排计划：
- 群会话把成员说的航班、竹林和 Tom 的花生过敏写进了交给 Work 的请求，并注明“只安排，不实际预订”（G2）。记忆里没有记下过敏，只有一条关于工作区的感知层观察。
- Work 新建了工作区，做了一个流式页：按天写的富文本，加一个 todo 块，里面三条怀石待办，都写明要先请店家确认过敏。
- 授权只给了行程页，见 W4。
- 群里的回复是普通 Markdown 链接，没有卡片（G1）。回复里说“四位成员登录后都能修改……新进群的成员不会自动获得编辑权限”。maya 打开链接能看到行程页。

订餐：Alice 在群里说“怀石就订这家，4 月 13 日 18:30，4 个人，「花」”。过程见 §2.4 末尾。fixture 收到的只有一次 `POST /confirm`，没有最终提交，也没有卡号。

剪片：
- 这一步是在群里 @Jarvis，不是侧栏。请求是“剪成 30 秒左右，轻快一点，最后停在风景照，放到照片页，大家都能看能下载”。
- 素材是 Alice 后来加的「照片」页，里面 10 个文件：照片 4 张（其中一张近似重复）、HEIC 2 张、视频 3 段（含 1 段 iPhone HEVC）。
- 它没有去生成（F1），选片和排序的做法见 F2。
- 用 SSIM 比对，确认最后一帧就是那张风景照。
- 成片 29.5 秒、1280×720 H.264、5.7 MB。用 `bucket put` 上传后，`aiws add --asset` 放在目录块下面，画布上显示“胶片图标 + MP4”（F4、F5）。
- 群成员看不到照片页，它没有放宽权限，报了 blocked（F9）。

## 10. 实施记录（12-11）

除 T3、T11–T13（本期不做）外，§4 都实施了。**没提交、没部署**，真实 Zone 和 PVE 三 Zone 的 DV（§5）都没跑。细节、测试和偏差记在三份子 TODO 的 §8，这里只记子 TODO 之外的几项和总的状态。

| 项 | 状态 | 落点 |
| --- | --- | --- |
| T1 链接卡片 | 已做，websdk 测试 26/26，MessageHub e2e 5/5 | websdk `src/buckyos_link.ts`（`recognizeBuckyosLink`）；Desktop `components/conversation/history/LinkCards.tsx`、`messageLinks.ts` |
| T2 记成员说自己的事 | 已做 | `behaviors/groupchat_route.toml` 的 Memory 一条 |
| T4 手册 | 已做 | `aiworkspace_template_dev/SKILL.md`（先用场景模板、回复说明谁能编辑）、`references/sharing.md`（整个工作区授权、DID 登录、`buckyos group members`）、`references/content.md`（照片目录块）、`references/controls.md`（场景模板，S16） |
| T5 | 已做，见 [aiws-group-did-login-todo.md](aiws-group-did-login-todo.md) §8 | D5 的 control-panel 流程测试没做 |
| T6、T7、T14、T22、T23 | 已做，见 [aiws-directory-control-todo.md](aiws-directory-control-todo.md) §8 | |
| T8、T9 | 已做 | `cmd_skills/browser/SKILL.md` 的 “Forms and handover”：对外承诺先 `ask_user` 确认，付款停在付款页、handover 后问“已付 / 不订了” |
| T10 | 已做，`lib/ask_test.ts` 10/10 | `ask_user --browser`（需要 `$OPENDAN_AGENT_DID`）和 `--link`，写进通知的 `source.link`；`work_simple.toml` 一句 |
| T15–T17 | 已做，见 [aiws-scene-template-schema-todo.md](aiws-scene-template-schema-todo.md) §8 | S4（推到 ndn.buckyos.org）只写了脚本，没动线上机器 |
| T16 查群成员 | 已做 | websdk CLI `buckyos group list` / `group members <group_did>`（`cli/modules/group.ts`） |
| T18–T20 | 已做，`map.spec.ts` 2/2 | 标准表 `buckyos.place@1`、地图控件（`controls/map.ts`、Desktop `ui/controls/map/`）、导航链接 |
| T21 | 只出了交互稿 | [aiws-photo-wall-interaction-draft.md](aiws-photo-wall-interaction-draft.md)，§7 有 4 个问题等 owner |

**和方案不一样的地方：**
- 团队旅游模板建好时只有一个“其他”照片目录：建工作区时地点表是空的，按地点建目录块要等有了地点再加（手册写了怎么加）。所以向导里“选一个 Files 文件夹、按地点建子文件夹挂上去”这一步没做；建好后 owner 在照片目录的“更多”菜单里挂上（C19）。
- websdk 和 buckyos-base 都有改动，要先推，再推 buckyos。

**测试：**
- Rust：aiworkspace 的 core、store、server 合计 500 个测试都过了。`activity.rs` 在机器负载很高时会因为 5 秒内起不来服务而失败，单独跑能过。
- Desktop：`tsc -b` 通过，改过的文件 eslint 干净；WASM 已按最新的 core 重建。
- e2e：directory 各 spec、renditions、datasource、scene、map 都过了。
- 两个既有失败，都和这次的改动无关：
  - `directory-save.spec` §7.4：`closeSelect` fixture 找英文的“Close dialog”；
  - `basics.spec` (b)：表格单元格的按钮和输入框用了同一个 `aria-label`，是 11-28 已提交的表格代码。

**没验证的：** 真实 Zone 上 Jarvis 用模板建工作区、群成员用 DID 登录进来、手机上传 HEIC、打分、地图瓦片（OSM）和系统导航，都没跑。
