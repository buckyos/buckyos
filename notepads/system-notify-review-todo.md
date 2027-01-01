# 系统通知梳理与改进 TODO

2026-12-31 · 由 #1028 引出。**规则已由 owner 定完（§4），还没有动代码。** 依据是 main `a93395cf7` 的源码和 issue 原文，没有在真实 Zone 上复现。

**要解决的问题**　近四周和通知有关的 issue 有十来条，用户的感受可以归成三句话：

- 通知看过了，角标不掉，要一条一条点「知道了」。
- 在电脑上不知道来了新通知，要自己去 MessageHub 翻。
- 从通知进去办事，办完以后通知还在，或者找不回原来那条通知。

**本文用词**　通知有两种类型：**告知**（`notice`，告诉用户一件事）和**提问**（`input`，等用户回答，答案就是 TaskMgr 人工任务的结果）。等级有 `quiet`、`normal`、`timely`、`urgent` 四档。

## 1. 近四周的通知 issue

| 类别 | issue | 现状 |
| --- | --- | --- |
| 已读、待处理的含义 | #1028 看过仍未读，已读仍算待处理 | 未处理 |
| 该提醒时没提醒 | #796 电脑上没开 MessageHub 时没有提醒；#809 标签页在后台时没有提醒 | 未处理。12-17 回复过“浏览器下的还不支持” |
| 不该提醒时提醒 | #923 iPad 补弹电脑上的旧下载失败 | 12-25 已修 |
| 通知和业务对不上 | #1007 从通知打开应用要再登录；#983 结果落在「浏览器」会话，找不回原通知；#986 要追加授权时只有文字报告；#922 下载失败后找不到任务记录 | #1007 已推送，等 iPhone 复测；其余未处理 |
| 卡片状态慢、不可靠 | #1027 「知道了」按钮排在历史卡片后面才出来；#927 选择卡点击没有反馈 | #927 已修；#1027 未处理 |

#984（通知文案的语言）12-30 已修一部分，不在本文范围。

## 2. 现状：一条通知经过哪些地方

| 环节 | 现在的做法 |
| --- | --- |
| 发出 | `notify.send`。发送方定类型和等级；分类（待办、智能体、应用通知）由 msg-center 按发送方身份推导，只有系统服务能指定「待办」 |
| 落在哪 | MessageHub「系统通知」下的三个会话各放一张卡片。Agent 发的告知按等级另投到它和用户的会话。Agent 的提问 12-11 起改成普通聊天消息，不进系统通知 |
| 未读数 | 三处各算各的。MessageHub 的会话未读看邮箱记录；手机状态栏的铃铛是 `notify.summary` 的 `open` 加任务行数；会话里的筛选「待处理」是未读加已读 |
| 已读 | 三种办法：点卡片上的「知道了」；从深链 `?notify=<id>` 打开那一张卡片；在 BuckyOS App 的 Activity 里点“已读” |
| 结束 | 用户点「忽略」、到期、发送方撤回；提问被回答 |
| 提醒 | 手机布局有铃铛。电脑浏览器只有右上角 6.5 秒的提示。原生 App 有系统提醒，iOS 还是空实现 |

## 3. 根因

1. **“已读”被做成了要点的按钮。** 12-11 为了防止预加载误读，定的是“没有到达回执就保留显式确认”。所以只有从深链打开的那一张卡片会自动已读（[NotifyCard.tsx:66-79](../src/frame/desktop/src/app/messagehub/notify/NotifyCard.tsx#L66-L79)），在通知会话里正常浏览不算。普通消息的自动已读排除了通知（[store.ts:939](../src/frame/desktop/src/app/messagehub/api/store.ts#L939)）。「全部标为已读」也跳过通知（[unread.ts:26](../../buckyos-client-libs/packages/desktop-shared/src/messagehub/unread.ts#L26)）。结果是清通知角标只能逐条点。
2. **“待处理”有三套说法。** 「待办」会话、筛选里的「待处理」、还没回答的提问，三者互不相同。筛选把未读和已读都算作没结束（[model.ts:78-80](../src/frame/desktop/src/app/messagehub/notify/model.ts#L78-L80)），所以看过的成功通知一直留在「待处理」里。
3. **卡片状态要逐条去问。** 消息页带了正文，不带状态，每张卡片各调一次 `notify.get`，同时最多 4 个，先到先查（[watch.ts:281-288](../src/frame/desktop/src/app/messagehub/notify/watch.ts#L281-L288)）。告知没有变更事件（[api.ts:57-59](../src/frame/desktop/src/app/messagehub/notify/api.ts#L57-L59) 只订阅提问的任务），只能轮询；已读的告知不算结束，也继续轮询。这是 #1027，和第 2 条是同一个原因。
4. **电脑上没有提醒入口。** 铃铛和未读数只在手机布局里有（[DesktopRoute.tsx:878-879](../src/frame/desktop/src/desktop/DesktopRoute.tsx#L878-L879)）。MessageHub 图标没有角标，标签页在后台时没有任何提示。
5. **通知发出去以后没人管它。** 发送方会撤回的只有 Agent 的提问。余额耗尽、证书异常这类“状态”通知，恢复以后不撤。业务办完了（#983）或者需要用户再作决定（#986），也不会回头更新通知，或者再发一条可以回答的。
6. **通知和任务行是两条管道。** 铃铛数是通知数加任务行数（[trayModel.ts:44-46](../src/frame/desktop/src/desktop/tray/trayModel.ts#L44-L46)），任务行的“清除”只存在本机。#923 出在两条管道的交界。现在声明了任务行的只有下载一种任务（`download/v1`）。12-11 起新建的下载，终态已经由服务端的告知接管，结束后不再出任务行；旧版本建的下载结束后还会出，过了保留时间自己消失。所以这一条剩下的事很少，见 §5 第四批。
7. **`quiet` 的两处计数不一致。** `quiet` 的告知发出时邮箱记录就是已读，MessageHub 不显示未读；但它不算“读过”，仍计入铃铛数（[notify.rs:1647-1654](../src/frame/msg_center/src/notify.rs#L1647-L1654)），只能逐条点掉。新增好友、关注都是 `quiet`。这一条还没有人报。

对 #1028 方案的两点修正，已经体现在 §4 的规则里：

- 不需要新增“通知语义”字段。告知看过就结束，提问答了才结束，现有的两种类型已经够分。
- 不能直接去掉第 1 条里对通知的排除。普通消息的“可见”是列表的渲染范围（[ConversationHistoryPane.tsx:570-580](../src/frame/desktop/src/components/conversation/history/ConversationHistoryPane.tsx#L570-L580)），包含屏幕外预渲染的卡片。#1027 测到 17 张卡片全部挂载、屏幕上只有 2 张，那样一打开会话就全部已读。要用卡片自己已有的检查：页面在前台、窗口有焦点、卡片中心没被遮住。

## 4. 已经定下的规则

owner 2026-12-31：Q1–Q11 都按建议。下面把建议写成规则，编号沿用原来的问题号。Q10、Q11 是拆细时补问的。

1. **告知显示后自动已读。** 卡片实际显示并停留约 1 秒后自动已读，通知会话里的卡片和 Agent 会话里的副本都一样。条件是页面在前台、窗口有焦点、卡片中心没被遮住。卡片上不再放「知道了」，只留「忽略」。提问不变，看到不等于回答。这替换了 12-11 的“没有到达回执就保留显式确认”。
2. **「全部标为已读」包含告知。** 逐条调 `notify.ack`，Agent 会话里的副本一起已读。没回答的提问跳过。
3. **待处理只算没回答的提问。** 已读的告知归到「已处理」。提问卡片显示以后只清掉它的未读角标，提问本身留在「待处理」里，直到回答、忽略或失效。「待办」会话保留，表示“系统认为要你看的事”，里面的告知不计入待处理数。
4. **`quiet` 的告知不算数。** 按已读对待：不计入铃铛数，不弹提示，只在会话里留一条记录。
5. **电脑浏览器上的提醒。** 任务栏加铃铛，面板内容和手机状态栏的通知面板相同。MessageHub 图标显示消息未读数。标签页标题前加未读数。不做浏览器的系统通知。右上角的提示只对 `timely` 及以上弹出，`normal` 只加角标。
6. **发送方负责结束通知。** 写进 SDK 文档：
   - 状态类通知（余额耗尽、证书异常、连续失败）恢复时由发送方撤回，卡片显示“已解决”。
   - 业务办完时由发送方撤回或结案。
   - 需要用户再作决定时，给用户一个能点的入口，不只写文字报告。
   - 结果消息带上来源，能回到原来的请求。
7. **第三方应用的成功类通知只靠文档约束。** 成功类用 `quiet`；失败，或者用户正在等的结果，才用 `normal` 及以上。系统不替应用改等级，不加限频和合并。
8. **任务的终态由服务端发告知。** 铃铛里的任务行只表示进行中。现状已经基本如此，见 §3 第 6 条。
9. **这一轮不清理通知历史。**

10. **点开一条告知就算已读。** 在铃铛面板、右上角提示、原生提醒、App 的 Activity 里点开一条告知，不管它去卡片还是去业务页面，都算已读：那一行已经显示了标题和正文。提示自己消失、被点 × 关掉、只是出现在列表里，都不算。提问不受影响。一条提醒代表多条通知时，点开只打开列表，不批量已读。这替换了 12-11 的“业务页面没有到达回执就不算已读”。
11. **Agent 浏览器的升级要扩大范围时，开一条新的升级请求。**（#986）
    - 升级的 Work 发现要改的东西超出原请求时，停在安全状态，写好说明，用新的名字再开一条请求并发通知，写清原范围和新范围。主人在同一张确认页上点“升级”或“暂不”。不用 Agent 的提问，它 3 小时没人回答就超时。
    - 原请求跟着新请求的结果走：新请求做完，两条一起关；主人对新请求点“暂不”，原请求也记成“暂不”。
    - 要改共享的 Spider 代码、只能等平台修的情况，不开请求，在报告里写明“等上游修复”，附上可以转交的诊断摘要。

## 5. 要做的事

四批可以分开做、分开发。每批先补用例再改代码。落盘格式都不变；`notify.*` 的请求和返回不加字段。

### 第一批：已读和待处理（规则 1–4、10，对应 #1028、#1027）

Desktop：

- [x] **告知卡片显示后自动已读。** 现在的可见性检查（[NotifyCard.tsx:66-79](../src/frame/desktop/src/app/messagehub/notify/NotifyCard.tsx#L66-L79)）只在深链到达那张卡片时生效，去掉这个限制，对主记录和副本都生效。加约 1 秒的停留：离开屏幕、页面转到后台或窗口失去焦点就重新计时。失败时在卡片上显示错误，下次显示时再试。只在本人查看自己的消息时生效（`handleNotify === true`）。
- [x] **去掉「知道了」按钮**，保留「忽略」。
- [x] **点开就算已读。** 铃铛面板的行和右上角提示用的是同一个行组件（[TrayButtons.tsx:376-390](../src/frame/desktop/src/desktop/tray/TrayButtons.tsx#L376-L390)），点开时如果是未读的告知，先置已读再跳转；置已读失败不挡跳转。行上的「已读」「清理」按钮保留。Agent 浏览器主页已经是点开即已读，不用改。
- [x] **提问卡片显示后清未读角标。** 用同一套检查，动作改成把这张卡片的邮箱记录置已读（`msg.update_record_state`），不调 `notify.ack`，不动任务。
- [x] **「全部标为已读」包含告知。** [unread.ts](../../buckyos-client-libs/packages/desktop-shared/src/messagehub/unread.ts) 现在滤掉了所有通知，改成把未读的告知另列出来逐条 `notify.ack`，提问跳过。这份代码 BuckyOS App 也在用，两边一起验。调用处是 [store.ts 的 markAllRead](../src/frame/desktop/src/app/messagehub/api/store.ts#L972)。
- [x] **筛选和计数。** [model.ts](../src/frame/desktop/src/app/messagehub/notify/model.ts) 的「待处理」改成“提问且未回答”，「已处理」改成“已结束的，加上已读的告知”。未读的告知只在「全部」里。「待处理」上显示数字，用 `notify.list {kind: input, status: [open], category}` 取。
- [x] **少查、先查看得见的。** [watch.ts](../src/frame/desktop/src/app/messagehub/notify/watch.ts)：已读的告知读一次后不再轮询，回到前台和 Zone 恢复时照旧重读。卡片进入屏幕附近才开始查状态，屏幕外预渲染的卡片不占查询名额。
- [x] **量一次再决定。** 上一项做完后用 #1027 的 17 条和 64 条场景量可见卡片的按钮出现时间。还慢的话，再做“按当前窗口的通知批量查”，这要在 msg-center 加一个方法，动手前先说。　→ 2026-12-31 量过（mock，每次 `notify.get` 250 ms）：17 条时屏幕上两张卡片 369 ms 可用，64 条时 396 ms，都只查了 5 张；issue 里的基线是 1.02–1.27 s 和 4.01 s。不需要在 msg-center 加批量方法。

msg-center：

- [x] **`quiet` 的告知按已读对待。** [notify_view](../src/frame/msg_center/src/notify.rs#L1487) 和 [notify_summary](../src/frame/msg_center/src/notify.rs#L1631) 里，等级是 `quiet` 的告知直接算已读。已有的数据不用改。
- [x] **核实：提问结束后主记录的未读有没有清掉。** 读代码看，提问被回答、撤回、过期时都不动邮箱记录（[close_row](../src/frame/msg_center/src/notify.rs#L1828)、[sweep_notifies](../src/frame/msg_center/src/notify.rs#L1875)）。主记录如果是未读，会话角标可能一直留着。先在 `test_notify.rs` 写用例确认；确实如此就在提问结束时把记录置已读。　→ 2026-12-31 用例确认：确实不清。已改成提问结束（回答、忽略、撤回、过期）时把主记录和副本置已读；回答由清扫得知，至多约 30 秒。以 Chat 消息提出的 `agent.question` 不动。

BuckyOS App：

- [x] Activity 的行和原生提醒点开时，未读的告知置已读，和 Desktop 同一条规则。代表多条通知的汇总提醒只打开列表。入口：`BuckyOSApp/src/pages/main/Activity.tsx`、`BuckyOSApp/src/features/content/openService.ts`、`clientRuntime.ts`。
- [x] Activity 里行上的“已读”保留。打开卡片后走上面同一份卡片代码。核对铃铛数和原生提醒在已读后同步消失，`quiet` 不再计数。入口：`BuckyOSApp/src-tauri/src/notify/`。　→ 2026-12-31 读代码核对：原生侧每轮按 `notify.list {status:[open]}` 收回已不在 `open` 的提醒，计数取 `notify.summary`，`quiet` 本来就不出原生提醒；原生侧没有改代码。

文档：

- [x] [System Notify.md](<../design/message_hub/System Notify.md>) §1.1 里“保留显式确认”的那一句、§2.2 的状态表。
- [x] `sdk/zh_CN/app-notify.md` 里 `quiet` 的说明。只改中文稿，译文按翻译流程重新生成。
- [x] [BuckyOS APP 系统通知产品优化.md](<BuckyOS APP 系统通知产品优化.md>) §3.2 第 4 条，注明被本文的规则 1 和规则 10 替换。

**验收**

- 用 #1028 的三条通知：两条成功告知，一条提问。

  | 步骤 | 未读 | 待处理 |
  | --- | --- | --- |
  | 初始 | 3 | 1 |
  | 两条成功告知各显示 1 秒以上 | 1 | 1 |
  | 提问卡片显示 1 秒以上 | 0 | 1 |
  | 回答提问 | 0 | 0 |

  每一步在另一台设备刷新后数字相同。
- 不该已读的情况：标签页在后台；卡片预渲染在屏幕外；快速滚过，停留不到 1 秒；卡片被弹窗盖住。这四种情况下未读数都不变。
- 提问不会被自动回答或忽略。「全部标为已读」之后提问仍在「待处理」里。
- 一条 Agent 发的告知在通知会话和 Agent 会话里各有一张卡片，看到其中一张后，两边的未读都清掉。
- 发一条 `quiet` 的告知：铃铛数不变，没有提示，会话里看得到。
- 手机布局下造一条下载失败，在铃铛里点开：到任务中心的那个任务，铃铛数减一，另一台设备刷新后一致。右上角提示自己消失或被点 × 关掉：未读数不变。在铃铛里点开一条提问：仍在「待处理」里。
- #1027 的 17 条场景：屏幕上看得见的两张卡片在第一批查询里；停留 1 分钟，已读告知的查询次数不再增加。
- 回归：`pages/messagehub-notify.spec.ts`、`datamodel/messagehub-notify.test.ts`、`cargo test -p msg_center test_notify`、`BuckyOSApp` 的 `view.test.ts`。

### 第二批：电脑上的提醒入口（规则 5，对应 #796、#809）

- [x] **任务栏加铃铛。** 复用手机状态栏的通知面板（[TrayButtons.tsx](../src/frame/desktop/src/desktop/tray/TrayButtons.tsx) 的 `NotificationTray`）。数据不用新接：电脑浏览器下托盘数据已经在读，现在只喂给右上角提示。入口：[DesktopTaskbar.tsx](../src/frame/desktop/src/desktop/DesktopTaskbar.tsx)。
- [x] **MessageHub 图标显示消息未读数**，桌面图标和任务栏上的都显示。数字取 `notify.summary` 的 `messages.unread`，不含系统通知会话和免打扰的会话。图标角标现在只有“忙”和“出错”两种圆点（[DesktopRoute.tsx:1622](../src/frame/desktop/src/desktop/DesktopRoute.tsx#L1622)），加一种数字。
- [x] **标签页标题前加未读数**，形如 `(3) BuckyOS`，数字是消息未读加铃铛数。单独打开的 MessageHub 页面同样处理。
- [x] **右上角提示只对 `timely` 及以上弹出。** 入口：[notificationHints.ts](../src/frame/desktop/src/desktop/tray/notificationHints.ts)。
- **验收**　电脑浏览器打开桌面，不开 MessageHub。另一个账号发来一条消息：MessageHub 图标和标签页标题出现数字。切到别的标签页再发一条：标题上的数字变化。打开会话读完：两处数字清掉。发一条 `normal` 的告知：铃铛加一，不弹提示；发一条 `timely` 的：弹提示。手机布局不变。

### 第三批：发送方约定（规则 6、7，对应 #983、#986）

约定和文档：

- [x] 把规则 6 的四条和规则 7 写进 `sdk/zh_CN/app-notify.md` 和 [System Notify.md](<../design/message_hub/System Notify.md>)。
- [x] 撤回原因加一个 `resolved`，卡片显示“已解决”。入口：[NotifyCard.tsx](../src/frame/desktop/src/app/messagehub/notify/NotifyCard.tsx) 的 `knownReasons` 和十种语言的文案。

状态类通知恢复时撤回：

- [x] AICC 余额：该 Provider 实例下次调用成功，或者执行了 `clear_provider`，撤回这一周期的余额通知。入口：`src/frame/aicc/src/service/balance_notice.rs`。周期状态在内存里，进程重启后的那一条撤不到，写进已知限制。
- [x] node-daemon 的域名凭据和证书异常：恢复时撤回。入口：`src/kernel/node_daemon/src/domain/runtime.rs` 的 `notify_owner`。
- [x] 其余发送方过一遍，是“状态”的照此处理：OpenDAN 的连续同步失败（`lib_opendan/src/sync.rs`）、Goal 连续失败（`host/goals.rs` 的 `tell_failing`）。

Agent 浏览器的升级流程。已经读过代码，现状是：

- 升级通知是 Agent 按手册发的一条告知，等级 `normal`，幂等键 `upgrade:<goal_id>:<name>`，链接 `/?agent_browser=<agent>&upgrade=<name>`（`goal_skills/spider_ops/SKILL.md` 的 “Asking for an upgrade”）。
- 主人在确认页上点“升级”或“暂不”，只改 `spider.json` 里请求的状态，并向「浏览器」会话发一条固定格式的消息（[controller.ts 的 decide](../src/frame/desktop/src/app/agent-browser/site/controller.ts#L640)）。通知没有任何变化，也没有地方记着它的 `notify_id`。
- 升级的 Work 做完后调 `site upgrade close`，也不动通知。报告的 `result` 里有 `goal_id` 和 `sources`，没有升级请求的名字。
- 手册没有写“要改的东西超出这一个来源”时怎么办。

要做的：

- [x] **决定后通知跟着结束。** 主人点“升级”或“暂不”时，Desktop 把对应的通知置已读。Work 做完、调 `site upgrade close` 之后，按原来的幂等键取回这条通知并撤回，原因写 `resolved`。不往 `spider.json` 加字段。
- [x] **确认页说清楚去向。** 点“升级”以后，确认页写明由哪个 Agent 处理、结果发到哪个会话，并给一个“查看处理进度”的入口，直接到「浏览器」会话里这次请求的位置。入口：[UpgradeSheet.tsx](../src/frame/desktop/src/app/agent-browser/site/UpgradeSheet.tsx)。
- [x] **结果带来源。** 报告的 `result` 加上升级请求的名字。「浏览器」会话里的任务卡和结果消息显示“阅读源维护 · <来源名>”，可以回到这次请求。请求不再是 `open` 以后，它的链接现在只打开来源页，改成也能看到这次请求的记录：说明文件、决定和时间。　→ 2026-12-31 部分：结果带上了请求名，关闭后的请求链接能看到记录。任务卡和结果消息的“阅读源维护 · <来源名>”靠手册要求 Agent 给 Work 起这个标题，Desktop 没有强制。
- [x] **扩大范围时开新请求**（规则 11）。`reading_sources` 的 Upgrades 一节加上这种情况的做法：不改范围外的东西，来源的作业保持停用；写说明，包括原范围、新范围、影响哪些来源、风险、怎么验证；`site upgrade open <新名字>`，标题和摘要写明是对哪条请求的扩大；按 `spider_ops` 的格式发通知。`spider_ops` 里“Never twice”那一段补一句，说明这种请求不算重复。
- [x] **原请求跟着新请求走。** 新请求做完时两条一起 `site upgrade close`；主人对新请求点“暂不”时，原请求也 `site upgrade dismiss`。
- [x] **分开显示几种状态**：已接受、处理中；等主人对新请求作决定；等上游修复；已完成。不给 `spider.json` 的升级记录加状态或字段，这个格式已经随 ver0 发布，加了就要升版本、写转换。“等主人对新请求作决定”由“同一来源有一条更晚的、还开着的请求”推出来；“等上游修复”由这次请求对应的 Work 的结果推出来，靠上面“结果带来源”那一项关联。
- [x] **手册和固定消息一起改。** `cmd_skills/reading_sources`（Upgrades、Report 两节）、`goal_skills/spider_ops`（Asking for an upgrade）、`cmd_skills/browser`、`site/messages.ts`。按 AGENTS.md 的联动表跑对应的检查：`deno test -A lib/ commands/`，命令对着 `site --help` 和 `agent-session notify --help` 核对。
- **验收**　连续处理两个来源的升级（#983 的场景）：每条结果都能回到各自的请求；两条通知在决定后变成已读，Work 做完后显示“已解决”。让一次升级需要扩大范围（#986 的场景）：主人收到一条新的通知，在确认页上看到原范围和新范围；没有决定前不扩大任何权限，原请求显示为“等主人对新请求作决定”；点“暂不”后两条请求都记成“暂不”，重复点击不产生第二个 Work。余额恢复后，余额通知显示“已解决”，不再计数。

### 第四批：任务行（规则 8）

- [x] 核对模型安装用的下载任务建在哪个版本上（`src/frame/control_panel/src/model_apps.rs`），它的终态现在由谁提醒，会不会重复。　→ 2026-12-31 核对：权重下载建在 `download/v1` 版本 2（`model_apps.rs` 用 `DOWNLOAD_TASK_SCHEMA_NOTIFY_VERSION`，`system_notify: progress`，没有 `terminal_notify`）。终态由客户端的任务行提醒；服务端的下载失败告知只对版本 3 且没有 `install_task_id` 的任务发，不会重复。
- [ ] 旧版本建的下载任务都过了保留时间以后，去掉铃铛面板里的“清除已完成”和本机的清除记录（[trayModel.ts](../src/frame/desktop/src/desktop/tray/trayModel.ts)）。　→ 2026-12-31 没做：前提还不成立。模型安装的权重下载仍在建版本 2 的任务，它的终态只有任务行在提醒，去掉“清除已完成”会让这些行清不掉。

### 这份 TODO 不覆盖的

- #922 下载失败后在任务中心找不到记录：原因没有定位，要先复现，和通知规则无关。
- #854 联系人预览和点击目标不一致：是会话列表的问题。
- #1007：代码已推送，等发版后在 iPhone 上复测。
- iOS 的原生提醒：还是空实现，另列。

## 6. 没有核实的

- 没在真实 Zone 上复现 #1028、#1027。#1027 的耗时数字是 issue 里的离线模拟。
- BuckyOS App 只看了 Activity 的“已读”入口和 iOS 提醒的空实现，原生提醒的补弹逻辑没有逐条核对。
- Agent 浏览器的升级流程读过代码和手册，没有跑过。升级的 Work 以 `blocked` 结束后会不会唤醒维护 Goal，没有查。
- 提问结束后主记录的未读有没有清掉，只读了代码，没跑用例，列在第一批里核实。（2026-12-31 已用用例核实并修掉，见第一批。）
- Flux 是第三方应用，没看到它的源码，等级按 issue 里写的“普通 notice”理解。
- 自动已读对 Agent 会话里通知副本的影响：`notify.ack` 会把所有副本一起置已读，预期未读数一致，没测。（2026-12-31 Desktop 的 mock 用例覆盖了；真实 Zone 没测。）

## 7. 实施记录（2026-12-31）

四批都在分支上做完，除了第四批第二项（前提不成立）。三个仓库各一个分支：

| 仓库 | 分支 | 内容 |
| --- | --- | --- |
| buckyos | `worktree-system-notify` | Desktop、msg-center、AICC、node-daemon、OpenDAN、`site` 命令、手册、文档 |
| buckyos-client-libs | `system-notify` | `@buckyos/desktop-shared` 0.1.2：`collectUnreadRecords` 另列未读的告知，`ackNotices`，`ConversationReader.markRead` 连告知一起标 |
| BuckyOSApp | `system-notify` | `openNotification` 点开未读的告知先 `notify.ack`，再刷新原生侧的计数 |

合并顺序：先发 `@buckyos/desktop-shared` 0.1.2（“Publish desktop-shared” 工作流），buckyos 的 Desktop 依赖已经写成 `^0.1.2`，没发之前 CI 装不到。

和设计不完全一样的地方：

- 「全部标为已读」按字面做：告知逐条 `notify.ack`，没回答的提问连它的未读角标也不动，要等卡片显示出来才清。所以点完以后 MessageHub 的总未读可能还剩几条（都是没看过的提问）。想让它把提问的角标也清掉的话，改 `unread.ts` 一处。
- 任务栏的铃铛、图标数字、标题数字只在浏览器里的桌面布局出现（和右上角提示同一个条件）。单独打开的 MessageHub 页面为了标题上的数字也会启动托盘的读取。
- 撤回原因是 `resolved` 时，卡片的状态标签直接显示“已解决”，不再显示“已撤销”。
- Agent 浏览器“同意升级”的固定消息多了一行可选的 `Widens: <id>`，Work 的报告约定了 `result.upgrade` 和 `result.upstream`。
- 状态类通知的撤回里，AICC、node-daemon、OpenDAN 同步任务把通知 ID 记在内存里，进程重启前发的那条撤不到；Goal 连续失败和升级请求按幂等键取回，不受重启影响。Goal 结束等待重启、Loader 运行环境不可用这两条是一次性事件，没有处理。

没有验证的：

- 没有在真实 Zone 上跑过。Desktop 的验收都在 mock 上（Playwright），msg-center 和各发送方是单元测试。
- 真实 msg-center 上“按幂等键取回再撤回”的路径（`site upgrade close`、Goal 连续失败）只有单元测试。
- `sdk/app-notify.md` 的英文和法文译文没有重新生成（改动前就已经落后于中文稿）。

