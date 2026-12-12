# BuckyOS APP 系统通知产品优化

本文供 CodeAgent 在现有实现上逐步接入系统服务和应用。首批目标是让同一件事只提醒一次，已读状态跨端同步，点击后能直接找到处理位置。

**状态**　产品规则和首轮实施建议，尚未实施或联调。2026-12-11 按本地源码、清单与测试用例静态核对，基线为 `buckyos@1499620ae`、`BuckyOSApp@0253782`、`buckyos-websdk@e6fa2bf`。文中的“已有”指能在该基线找到实现，“建议”“拟增”是待实现方案。未实测的行为不标为已验证。

**阅读顺序**　§1–4 是产品规则和事件编号，§5 是发送与权限约定，§6 是可直接拆单的改动清单，§7 是验收和测试入口，§8 保留待决项。先用 T1 的一次普通文件下载失败跑通两端，再切 M1 和 A1/A2。每批只改本批依赖的生产端和消费端。

**路径**　下文 `kernel/`、`frame/`、`tools/`、`apps/` 相对 [buckyos/src](../src/)，`Desktop/` 指 [frame/desktop/src](../src/frame/desktop/src/)，`App/` 指同级 [BuckyOSApp](../../BuckyOSApp/)，`SDK/` 指 [buckyos-websdk](../../buckyos-websdk/)。现有契约见 [System Notify](<../design/message_hub/System Notify.md>) 和 [应用通知 SDK](../sdk/zh_CN/app-notify.md)。系统通知中心沿用 MessageHub 的“系统通知”分类会话和详情卡片。

## 1. 先决定一件事由谁通知

| 发生了什么 | 由谁告诉用户 | 用户在哪里接着处理 |
| --- | --- | --- |
| Agent 后台工作需要用户回答、确认或作决定 | Agent 通过普通 IM 消息发起 Ask User | 回到原问题，回答后继续任务 |
| 额度耗尽或 LLM Provider 不可达，Agent 已无法组织回复 | 运行时或相关系统服务产生系统通知 | 在 System Notification Center 查看错误详情和处理入口 |
| 应用后台任务失败，或重要的长任务成功 | 负责该任务的服务产生系统通知 | 查看失败原因、重试入口或任务成果 |
| 好友、关注、评论等社交与协作事件 | 业务应用按事件确定接收人，申请发送系统通知 | 打开对应关系、内容或评论 |

### 1.1 Agent 主动说话，沿用普通消息路径

凡是 LLM 已经能够处理并以 Agent 身份告诉用户的内容，原则上都可以走 Message Tunnel。Ask User 即使很紧急，也仍是普通消息。沿用 Default UI Session 和已有消息路由，配置了 Telegram 等 Message Tunnel 的用户可以通过相应渠道收到消息。保留原任务和原会话的关联，用户应能回到需要回答的位置。

**核对结果**　`tools/buckyos-agent/lib/ask.ts` 的 `askUser` 一次调用 `notify.send` 就能产生两处展示。msg-center 写分类会话主记录，又向 Agent 会话投递副本。当前两处都是 `kind=notify`，同一个 `notify_id` 还关联着等待用户回答的任务。先按 ID 区分主记录、副本和额外的业务发送，再按 §6.3 改投递。仅删调用会丢失等待和恢复能力。

**验收底线**　站内始终有一个可回答的普通 IM 问题。外部 Tunnel 按已有路由和用户选择投递。IM 未读可找回，读过但未答仍能从原会话继续。系统通知中心、通知角标和系统弹窗都不另记这道题。网页关闭且未配 Tunnel 的即时触达见 §8。

### 1.2 Agent 出故障，系统报告，相关会话留痕

用户交代一个任务后离开，运行时调用模型失败。用户从系统通知中心查明额度耗尽，补充额度后回到会话，说“继续刚才的任务”。这时 Agent 需要知道两次对话之间发生过什么。

1. 系统通知中心保留一条故障通知，承载错误详情和处理入口。即使 LLM 完全不可用，这一步也能完成。
2. 发起任务的 Session 在出错时间点显示一行灰色小字，例如“14:32　任务因模型额度不足中断”。这里的 Session Notification 指会话内的状态行。复用现有状态行渲染，补齐持久历史来源，避免再次弹出提醒或生成 IM 未读。
3. Agent 读取 Session History 时能看到这条简短记录。建议保留任务引用和故障引用，按需查详情。会话里的记录只说明当时发生了什么，继续前还要检查任务当前状态。
4. 其他会话和无关任务的错误不自动写入本会话。用户请主 Agent 排障时，由 Agent 按已有诊断流程主动查询有权访问的通知和日志。

主 Agent 应能感知相关组件的异常。需要覆盖哪些组件、主动提供多少摘要仍待确定。首轮优先打通本会话发起的任务，不全量注入系统通知。

## 2. 通知区、Activity 与跨端状态

系统通知区决定当下是否弹提示。Activity 决定稍后能否回看。系统通知中心承载系统通知详情和处理动作。现有 UI 可以共用面板，维护时分别判断这三项行为。

| Activity 策略 | 收到时 | 已读后 | 主动清理后 |
| --- | --- | --- | --- |
| 不展示 | 不进入面板 | 无变化 | 无变化 |
| 仅未读 | 显示 | 从各端面板移除 | 从各端面板移除 |
| 保留 | 显示 | 仍可回看，去掉未读标记 | 从各端面板移除 |

“我知道了”一类提示可用“仅未读”。好友、关注、评论等社交动态默认保留。保留时长应能按事件配置，具体期限待定。建议首轮沿用现有历史保留策略，不自行增加自动删除期限。Activity 隐藏、清理提醒、删除业务内容和解决故障是不同动作。

**跨端规则**　同一接收人的同一条提醒在 Web、桌面 APP、移动 APP 上共享已读和清理状态。普通消息提醒也遵循这一原则。一个端点开并成功到达目标，其他端应更新未读数、角标和列表。清理后，其他端不再展示该提醒。其他接收人的状态互不影响。

**建议实现**

- 优先复用服务端的通知记录及 IM 已读机制。各端通过现有事件同步或重新拉取恢复状态。IM 提醒关联原消息，避免另建一套彼此冲突的已读计数。
- 按接收人和业务事件识别同一次通知。重试、重连和跨端回放不能新增提醒。已清理的记录不能被迟到的已读或投递事件恢复。后续新评论、另一次任务执行应能正常提醒。
- 弹窗自动消失不等于已读。建议用户显式标记已读或目标成功打开后再置为已读。跳转失败时保留重试入口。外部唤起暂按 §3.2 处理。
- 离线端重连时先对齐状态，再决定是否补弹。若宿主系统无法撤回已投递的原生通知，仍需同步 APP 内状态，点旧通知时重新检查目标。

### 2.1 状态由谁维护

| 对象 | 事实来源与操作 | 对展示的约束 |
| --- | --- | --- |
| 普通 IM，包括改造后的 M1 | 用户邮箱记录。沿用 `msg.update_record_state` 置 `READ`，群聊继续用原有已读标记 | 自动收起、关闭浮层不写已读。主动清理 IM 提醒按对应记录已读处理，消息和待答问题保留 |
| 系统 `notice` | `notify.get` 的 `status`。`open → read` 用 `notify.ack`，`open/read → dismissed` 用 `notify.dismiss`。发送方撤销走 `notify.cancel` | 已读可再清理。`dismissed/expired/canceled` 不再弹、不进 Activity、不计未读。不得删除原对象 |
| 系统 `input`，含历史问题 | TaskMgr `human.input/v1` 的结果决定 `answered/dismissed/expired/canceled`。`answerNotify` 或卡片经 `commit_result` 提交，带 `expected_revision` | 看过仍为 `open`。忽略会结束任务，必须明确告知。禁止批量已读顺手回答或忽略。M1 只复用这层答题能力 |
| TaskMgr 进度 | `task_id` 指向真实任务，进度独立更新。现有 `dismissTask` 只保存在本机 | 进度结束后，已接入 T1/T2 的提醒由对应 `notice` 接管。清理不取消任务，不能靠本地隐藏任务实现跨端清理 |

`notify_view` 对 `notice` 还会读有效邮箱记录。主记录需要 `home_unread`，另计投递成功的 native 副本，任一有效记录已读或归档即可影响状态。MessageHub 的可见消息回调也会写已读。新规则要同时覆盖卡片可见、显式按钮、批量操作和业务跳转，防止后台预加载、滚过相邻卡片或打开错误页面提前写已读。显式确认走 `ack`，让其余副本同步。

### 2.2 同步和计数

- 服务端按接收人维护 `notify.summary` 的 `notify.open` 及 `todo/agent/app` 分项、`messages.unread`。任务进度单列。Web 的 `desktop/tray/trayModel.ts` 目前把任务行也加进铃铛，APP 还有多 Zone 总数。验收先在同账号同 Zone 比较各分项，已被通知接管的任务不再贡献第二份计数。
- “不展示”只影响 Activity。是否弹窗由事件策略和用户偏好决定。进入系统中心的 `open` 仍按现有规则计数。M1 不生成中心条目。保留型 `notice` 在 `read` 后可回看，历史 `input` 已答可回看，关闭态按上表过滤。`expires_at_ms` 是业务过期时间，不能充当展示保留期。
- 写成功先合并返回的最新视图，再刷新列表与摘要。事件仅触发重读，轮询、切前台、重连都要能恢复。按 `Zone + 用户 + notify_id` 隔离缓存，连接切换后丢弃旧响应。同一 ID 的终态优先，禁止迟到的 `open` 覆盖 `read` 或终态。失败提示重试并重读，不能把超时当成功或把读失败当空列表。
- IM 批量已读复用 `Desktop/shared/messagehub/unread.ts` 的 `collectUnreadRecords / markRecordsRead`，以操作时的 `sort_key + record_id` 为上界。侧栏清理一条原生提醒时只处理它指向的记录，不能误读同会话后来收到的新消息。

## 3. 把 BuckyOS APP 专用 URL 接入所有通知

每个通知构建方都要能指明用户点击后应落在哪个对象、哪个位置。将专用 URL 与 Jump 作为本轮公共接入工作，先检查现有协议注册、路由解析和打开窗口逻辑。由公共入口处理环境差异，避免应用各自拼接平台链接。

| 点击位置 | 预期行为 |
| --- | --- |
| BuckyOS APP 内 | 在当前 APP 内定位目标，优先复用已打开的合适窗口或页面 |
| 浏览器，已安装 APP | 经 Jump 优先唤起本机 BuckyOS APP，携带完整目标 |
| 浏览器，未安装或唤起失败 | 建议提供“在网页继续”，保留同一目标，避免循环唤起 |
| 需要登录或切换 Zone | 建议保留原目标，完成身份确认后继续打开 |
| 目标已删除或权限已撤销 | 建议明确说明原因，并提供可访问的上级位置或通知详情 |

**构建与解析约定（建议）**　沿用已有 URL 规范表达目标 Zone、应用、对象类型、对象标识和必要的定位信息。通知标识用于回写状态，业务对象标识用于导航。链接不携带登录凭据或完整错误数据。打开时按当前用户重新校验权限。统一测试 APP 内导航、冷启动和浏览器 Jump 三条路径。

例如 AI Workspace 的评论要定位到具体 Workspace、页面和评论。Ask User 要定位到原问题。模型故障应先打开对应通知详情，再由详情进入额度或 Provider 设置。只打开应用首页不能通过验收。

### 3.1 当前可用的地址

| 目标 | Zone 页面 | 客户端 `app` 与应用内 `path` |
| --- | --- | --- |
| 通知详情 | `/messagehub?notify=nt-123` | `messagehub`、`/?notify=nt-123` |
| 具体消息 | `/messagehub?entityId=…&sessionId=…&messageId=…` | `messagehub`、`/?entityId=…&sessionId=…&messageId=…` |
| 任务详情 | `/taskcenter?taskid=t-42` | `task-center`、`/?taskid=t-42` |
| AI 处理入口 | `/app/ai-center/credit`、`/app/ai-center/usage`、`/app/ai-center/providers` | `ai-center`、`/credit`、`/usage`、`/providers`，按登录人可见性展示 |
| 关系资料 | `/app/my-network?entity=…` | `my-network`、`/?entity=…`。`/requests` 当前只到申请列表 |

`Desktop/app/standalone/address.ts`、`app/launchPath.ts` 负责地址和窗口参数互转。`app/messagehub/MessageHubLink.tsx` 的 `useNotifyLink` 目前通过 `notify.get → home.session_id + home.msg_id` 定位主卡片。普通消息用 `app/messagehub/launch.ts` 的 `messageHubMessagePath`，`messageId` 取锚点消息 ObjId，不能填邮箱 `record_id`、Agent 内部 Session ID 或 `notify_id`。H3、W1/W2 的评论锚点还需补，见 §6.5。

**同一目标的两种表示**　以下例子可用 `SDK/src/open_app.ts` 的 `formatAppOpenUrl` 与 `parseAppOpenUrl` 做往返测试。`zone` 传已登记的主机名，客户端再解析为 Zone DID。`path` 从应用根开始编码一次。

```text
https://alice.example/messagehub?notify=nt-123
buckyos://app.open?v=1&zone=alice.example&app=messagehub&path=%2F%3Fnotify%3Dnt-123
```

### 3.2 点击、回退与已读约定（建议）

1. **统一解析**。保留 `NotifyView.url` 作为可在 Web 打开的通知详情。`source.link` 表达业务入口，兼容既有站内路径和网页链接。按事件决定先看详情还是直达业务。禁止把所有 `source.link` 改成 scheme，现有 `usableLink`、`NotifyCard.safeLink`、APP `openPage` 均有各自的限制。跨应用定位建议只传 `notify_id` 经受信的通知入口重新取目标，尤其是有独立主机的 Workspace。
2. **APP 内**。复用 `App/src/features/content/openUrl.ts` 的 `readLink`、`openService.ts` 的 `openLink/openEntry` 和 `resolveOpenApp`。先核对提醒所属账号和 Zone，再查最新记录及目标权限。未知 Zone 不能静默添加或换成当前 Zone。登录或切换后重放一次，取消即停止。冷启动复用 `App/src-tauri/src/deeplink.rs` 的 `PendingLinks/deeplink_ready`，整条 scheme 不超过 4096 字节。
3. **浏览器**。当前 `frame/jump/jump-core.js` 的 `ACTION_PATHS` 与 `SDK/src/hybrid_sso.ts` 的 `JUMP_ACTION_PATHS` 只登记 `app_installer`。现有 `buildJumpUrl` 不支持打开通知。与 [scheme 与 Jump 规划](buckyos-scheme-jump-todo.md) 共用登记表和静态页，新增通知导航时同时改两端、`jump-page.js`、对应静态入口和测试。建议限定为已知 Zone 的消息或通知定位，参数放 fragment，按用户点击尝试 `app.open`。提供“在网页继续”，沿用同一目标，网页回退不再自动唤起。未部署前保留直接 Web 链接，不把 Jump 当上线前置服务。
4. **判定到达**。目标页完成登录、授权和定位并显示原对象后，由已登录目标端确认 `notice`。原生启动、`ViewInfo` 返回、窗口聚焦、浏览器失焦、Jump 超时都不算到达。建议业务落地页回传本次打开请求的关联 ID 和目标标识，宿主校验来自所开窗口和正确来源，重读后再 `ack`。无回执能力先保留显式“已读”。若该事件本就以详情为目标，卡片成功定位即可。业务直达失败退回卡片仍显示失败原因和重试，保持未读。
5. **校验边界**。按注册应用及所属域名、允许路径和字段构造目标，拒绝任意跳转地址、凭据、越权对象、重复关键参数和未知版本。Jump 不读通知正文、不承载 token、不执行审批或重试。使用当前登录态重新读取，已撤权或已删除时仅给出安全的上级入口。旧原生提醒指向已清理项时不复活它。

## 4. 首批通知对接表

编号仅用于关联产品规则、实现和验收。第 6 节列出实际调用点与接入进度。通用任务按服务和任务种类拆行，新增来源时同时维护两处。

### 4.1 触发条件、接收人和点击目标

| 编号 | 发送方与事件 | 接收人及触发条件 | 点击目标 |
| --- | --- | --- | --- |
| M1 | Agent 请求决策 | 需要作答的用户，产生新的 Ask User | 原会话的待答问题 |
| A1 | Agent 运行时报告额度耗尽 | 受影响任务的用户，模型调用已无法继续 | 本次错误详情及额度处理入口 |
| A2 | Agent 运行时报告 Provider 不可达 | 受影响任务的用户，任务因此中断 | 本次错误详情及诊断入口 |
| T1 | 服务或应用后台任务失败 | 任务发起人或负责处理者，任务进入失败状态 | 任务失败详情及可用操作 |
| T2 | 服务或应用重要长任务成功 | 等待结果的用户，任务被业务认定为重要且耗时较长 | 直接查看成果或结果页 |
| S1 | 好友关系服务收到好友申请 | 收到新待处理申请的一方 | 对应好友申请 |
| S2 | 好友关系服务确认新增好友 | 收到关系变更的一方 | 好友资料或对话 |
| H1 | Home Station 新增关注 | 被关注者 | 关注者资料 |
| H2 | Home Station 取消关注 | 被取消关注者，仅在能可靠获取事件时纳入 | 对应动态或关系详情 |
| H3 | Home Station 内容收到评论 | 内容作者 | 该内容下的具体评论 |
| W1 | AI Workspace 收到直接相关评论 | 内容作者、被回复者或被 @ 的可见用户 | 具体页面和评论 |
| W2 | AI Workspace 参与后出现新评论 | 已发表评论且仍有访问权的参与者 | 新评论所在页面和位置 |

### 4.2 展示参数与权限建议

“错误、提醒、信息”是产品语义。`NotifyLevel` 控制打扰程度，现有枚举值只有 `quiet/normal/timely/urgent`。下面是建议映射。任务失败高于成功、社交动态已读后保留、Agent 普通消息不重复发系统通知是产品约束。其余可据联调调整。

| 编号 | 语义与建议 level | 分组依据 | 类型 | 弹提示 | Activity | 发送范围 |
| --- | --- | --- | --- | --- | --- | --- |
| M1 | 随 IM | 会话 | 普通消息 | 随 IM | 沿用 IM，不重复写入 | 消息发送 |
| A1 | 错误 `timely` | 任务 | 模型额度故障 | 是 | 保留 | 系统故障 |
| A2 | 错误 `timely` | 任务 | 模型服务故障 | 是 | 保留 | 系统故障 |
| T1 | 错误 `timely` | 应用与任务 | 任务失败 | 是 | 保留 | 本应用任务通知 |
| T2 | 信息 `normal` | 应用与任务 | 任务成功 | 是 | 仅未读 | 本应用任务通知 |
| S1 | 提醒 `timely` | 申请 | 好友申请 | 是 | 保留 | 社交互动 |
| S2 | 信息 `quiet` | 好友关系 | 新增好友 | 否 | 保留 | 社交互动 |
| H1 | 信息 `quiet` | 关注关系 | 关注 | 否 | 保留 | 社交互动 |
| H2 | 信息 `quiet` | 关注关系 | 取关 | 否 | 保留 | 社交互动 |
| H3 | 提醒 `timely` | 内容 | 内容评论 | 是 | 保留 | 社交互动 |
| W1 | 提醒 `timely` | 页面或评论串 | 直接评论 | 是 | 保留 | 协作互动 |
| W2 | 信息 `quiet` | Workspace | 参与后的新评论 | 否 | 保留 | 协作互动 |

`App/src-tauri/src/notify/model.rs` 的 `NotifyItem::alert_level` 依次映射为不弹、静默弹、有声、紧急。`normal` 会弹。`quiet` 不发 Agent 会话副本，home 邮箱记录初始为 `Read`，但 `notice_record_ids(row, false)` 不把这条 home 当作读过的依据，`notify.get` 仍可能是 `open`。因此静默社交动态可计入中心待阅，显式 `ack` 后转 `read`。不能仅按 home 的颜色或 `level` 推导未读。首批无需 `urgent`。

`NotifyCategory` 只有 `todo/agent/app`，用来决定分类会话。上表的分组和类型不新增分类会话。分组只折叠视图，展开后每条都能独立定位、已读和清理。

### 4.3 容易漏掉或重复的情况

- **同一故障由多层捕获。** A1 或 A2 已经解释了本次任务中断时，T1 不再重复弹一次。建议由最了解原因的一层负责生成通知，其他层补充关联信息。中间重试失败与最终任务失败分开判断。
- **邀请链接访客。** 甲通过链接进入乙的 Workspace，只浏览时不自动接收后续评论。甲发表评论后，丙在该 Workspace 里再评论，甲原则上应知道。首轮建议按整个 Workspace 中甲仍有权查看的内容计算，是否缩小到页面或评论串待定。甲退出或失去权限后停止通知。
- **命中多个接收条件。** 建议同一评论对同一人只通知一次，直接回复优先使用 W1。排除评论者本人。分组只影响展示，不能吞掉不同评论的独立定位信息。
- **普通任务成功。** 默认不发系统通知。由业务方明确哪些任务值得等待结果，先列出任务种类，再决定是否需要统一时长阈值。

## 5. 发送、权限与数据契约

### 5.1 保持现有协议

- **入口**。[Rust 协议](../src/kernel/buckyos-api/src/msg_notify.rs) 和 `kernel/buckyos-api/src/msg_center_client.rs` 对应 [WebSDK](../../buckyos-websdk/src/msg_center_client.ts)。服务端从 [notify.rs](../src/frame/msg_center/src/notify.rs) 的 `notify_rpc → notify_caller → check_app_may_notify → notify_send → continue_send` 追。`notify.send` 传 `to_user/kind/prompt/idempotency_key`，可带 `level/category/source/expires_at_ms`。`prompt.title/message` 给人看，`source.operation` 是摘要，不用它们做程序判断。
- **持久化**。[notify.sql](../src/frame/msg_center/src/notify.sql) 的 `notifies` 保存投递进度、主记录、会话副本和关闭信息。`notify_id` 是主键。`(requester, idempotency_key)` 是唯一键，**不含接收人**。系统服务一对多发送须将规范化用户 ID 纳入 key。每个来源固定一个有权发送的主体，生成逻辑和参数编码保持稳定。不同主体即使给出同一 key 也不互相去重。
- **投递**。常规通知进入 `sysnotify:todo/agent/app` 之一，消息为 `MsgObjKind::Notify`、`content.machine.intent=buckyos.notify`。`notice` 不创建任务。`input` 创建并授予 HumanSet 任务权限后再投递。中断后用同一 key 续传，`sweep_notifies` 处理未完成投递和过期。`send_copy` 也可能保存 `ok=false`，已结束的行不会因同 key 重发自动补投失败副本。
- **可见性**。`notify.get` 读单条，`notify.list` 接受状态数组、分类、来源等过滤，按 `created_at_ms` 和 `notify_id` 分页，默认 50、最多 200，后续沿用 `next_cursor`。`notify.summary` 是当前用户角标来源，旧 Zone 不支持才回退。单独保留 `NotifyView.task_id` 表达答题任务，业务任务 ID 另传。

**T1 请求样例（只用已有字段）**　调用方为经认证的 control-panel，参数示意一条已确认失败的下载。发送成功保存服务端返回的 `notify_id`，重复执行同一终态处理应取回同一条。该示例用于核对现有 RPC。启用 §6.2 试点时按 §5.3 补 `source.event_type = "task.failed"` 和 `source.subject_task_id = "t-42"`，由服务端核对任务归属和终态。

```json
{
  "to_user": "alice",
  "kind": "notice",
  "level": "timely",
  "prompt": {
    "title": "下载失败",
    "message": "无法完成文件下载。打开任务查看原因。"
  },
  "source": {
    "operation": "下载文件",
    "link": "/taskcenter?taskid=t-42"
  },
  "idempotency_key": "download:failed:t-42:alice"
}
```

### 5.2 授权边界

| 检查 | 当前实现 | 本轮要求 |
| --- | --- | --- |
| 调用方 | `notify_rpc` 在 `obj://msg-center/notify` 校验 read/write，`notify_caller` 验证身份，外部用户不能直接访问 | `source.app_id/agent_did` 继续由服务端覆盖。不能相信请求自报的应用、Agent、角色或用户 |
| 应用申请 | `kernel/buckyos-api/src/permission.rs` 的 `APP_PERMISSION_NOTIFY = "msg-center/notify"`。`frame/msg_center/src/notify_apps.rs` 读取 AppDoc 声明、实例批准和用户开关 | 普通应用未安装或未声明返回 `NOTIFY_NOT_DECLARED`，禁用返回 `NOTIFY_DISABLED`。停发且不重试，已发记录仍按原权限可读 |
| 设置 | `notify.list_apps/set_app` 按用户和 `app_instance_id` 管理，未设置用安装批准。入口 `Desktop/app/settings/pages/NotificationsPage.tsx` | 保留按实例开关。系统服务、系统页和 Agent 不经过普通 App 开关分支，不得借此申请系统保留事件 |
| 接收人与类别 | 非系统调用者限自己的用户或 Agent owner。按身份推导 `app/agent`，系统可以指定 `todo` 等类别 | S/H/W 由收到可信事件的本地服务计算本地用户并逐人发。不能为跨用户互动放宽普通应用的接收人限制 |
| 操作 | `may_read/may_act_for_user/may_cancel` 分别检查读取、代用户操作和发送方撤销。答题再由 TaskMgr 检查 assignee 和 revision | 读通知不授予读源对象的权限。查看、重试、接受申请、支付等动作各走原业务鉴权和确认 |

**待补**　当前通用权限不包含事件白名单、等级上限和业务目标约束。建议在 `notify_send` 创建记录前按已验证调用方校验新事件。普通应用可申请既有通知权限，首轮只开放自己的业务任务和本应用页面，最高 `timely`。保留故障事件只允许可信系统路径，社交/协作事件只允许相应服务，问题模式只允许有绑定的 Agent 给 owner 发。若转发者是系统服务，还要验证原始业务归属。拒绝时返回可区分的权限或参数错误，记录脱敏原因，不产生记录、任务或副本。旧请求继续按已发布契约处理，不能从任意标题或 URL 获得保留身份。

### 5.3 建议的最小增量与既有字段映射

优先从已核实的业务对象和事件表推导，下面定义需要跨端传递的信息。若沿用等价字段，在本节写清映射。不要把分类枚举、URL、文案当成权限开关。

| 位置 | 建议字段及含义 | 缺省与校验 |
| --- | --- | --- |
| `NotifySource`（拟增字段） | `event_type` 表达细分事件，例如 `task.failed`、`aiws.comment.direct`。`subject_task_id` 关联失败任务，`group_key` 只供分组 | 旧请求可缺省。新事件由业务方显式提供，服务端按 §5.2 核实。业务发生时间与投递时间不同时可补 `occurred_at_ms`，不改分页顺序 |
| 现有 `NotifySendReq.idempotency_key` | 稳定的事件实例和接收人。故障键就是本次中断引用，成功后可用 `notify_id` 查详情 | 不另建去重表。键的各段需无歧义编码。重试时禁止用当前时间、随机数或展示文案重算 |
| `NotifyRow`（拟增策略），投影到 `NotifyView` | 服务端决定 `activity_policy = hidden / unread_only / keep`。投递模式建议分 `standard / center_only / conversation_only`，后两者分别用于故障和 M1 | 旧记录按 `standard`，缺策略默认保留历史且过滤已清理/撤销/过期。业务方不能直接指定高权限投递模式。旧 `input` 继续在原卡片作答 |
| `NotifySource.link` 和关联信息 | 业务链接，已有 `session_id/turn/call_id/goal_id/conversation` 按实际语义使用。M1 另保留接收人可用的 IM 锚点，见 §6.3 | 缺业务链接仍能从 `url` 打开旧卡片。服务端校验目标范围，客户端用最新视图覆盖旧消息快照 |

落字段前对照 [仓库约定](../AGENTS.md) 与 [触发规则](../harness/trigger_rules.md)。联动 Rust 类型、服务端编解码、WebSDK、Desktop 的 `shared/messagehub/msgobj.ts` 和 `app/messagehub/notify/model.ts`、App Rust 的 `NotifyItem` 与 TS 模型。协议保持旧请求和旧消息可读，既有字段不换含义。新客户端先能读两种数据，再开生产端。旧服务端未支持新行为时保持原投递，不能同时补发第二条。

**落盘检查**　`NotifyRow` 存在 `row_json`，即使不改 SQL 列也要检查格式。`kernel/node_updater/readers.toml` 当前 `msg-center` 登记 `rdb/msg-center/msg-center-main`、schema 13。先对照上一正式发布版。涉及已发布结构时，同一批改版本标记、登记和模块 reader，提供上一版转换、失败停止和回读测试，服务启动只读当前版本。Agent worklog、会话状态、Workspace 参与者记录也逐项核对。优先复用原业务记录、现有索引与恢复机制，新增持久数据先补模块数据设计。`Seen`、本地任务隐藏列表和页面缓存均可重建，不承担服务端已读或幂等职责。

## 6. CodeAgent 实施清单

按 §6.1 → §6.2 → §6.3/6.4 → §6.5 推进。每节先复现并补失败用例，再改实现。§6.1 的 Web 直达与回写先落地，Jump 可独立联调。下面的方框表示交付项，当前都未验收。

### 6.1 公共链路与三端状态

| 入口 | 已有实现 | 需要改的地方 |
| --- | --- | --- |
| Web 铃铛 | `Desktop/desktop/tray/trayRuntime.ts` 的 `startNotifies` 只拉 `open`。`TrayButtons.tsx` 的 `NotificationTray` 统一去 `notifyPath` | 维持未读快捷入口，接入 §3 的目标选择与显式已读/清理。保留项从 MessageHub 可回看，若 Web 提供完整 Activity 视图则同样使用下行过滤 |
| Activity 共享数据 | `Desktop/shared/activity/notifies.ts` 的 `NotifyPages` 分页读取所有状态，`feed.ts` 的 `ActivityFeed.publish` 和 `model.ts` 的 `mergeActivity` 合并通知、未读会话和任务 | 在共享层按 §2 投影。先用原始页维护游标和时间边界，再过滤展示。整页被过滤时仍能继续翻页。摘要与未读回退不能从过滤后的可见行数推算 |
| MessageHub | `Desktop/app/messagehub/notify/{api.ts,watch.ts,NotifyCard.tsx}` 读卡片、响应任务变动、轮询并提交答案。`conversationSource.tsx` 与 `api/store.ts` 处理可见消息 | `ack/dismiss` 的返回值同步给列表和角标。核对 `ConversationSurface.tsx` 的 `onVisibleMessages`，只给实际到达的目标回写。`input` 看过或滚出屏幕不能关闭 |
| APP Activity | `App/vite.config.ts` 通过 `@buckyos-desktop` 复用上述共享源码。`src/features/activity/useActivityFeed.ts` 监听唤醒和 `notify://changed`。`view.ts` 的 `rowActions` 对普通 `notice` 仅开放未读时的“已读” | 给 `open/read` 的保留型通知增加清理，`src/pages/main/Activity.tsx` 目前在返回 `ViewInfo` 时即 `ack`，改按 §3.2 判断。区分“全部已读”“清理提醒”和本地“移除已完成任务” |
| 原生提醒和托盘 | `App/src-tauri/src/notify/core.rs` 的 `Reader::poll` 读前 100 条 `open`、会话和任务。`model.rs` 的 `Seen/new_notifies` 首轮只建基线。`mod.rs` 的 recent 会移除已读 IM。`service.rs` 是 Android 后台路径 | 补齐已读/清理后的通知移除。`src/features/content/clientRuntime.ts` 的 `openAlert` 和 `openService.ts` 的 `openPreferred` 与 Activity 共用回写。汇总提醒只打开列表，不批量确认 |

- [ ] **刷新旧页状态**。`NotifyPages.refresh` 只补查旧页中的 `open`，旧页 `read → dismissed` 会漏。重连、重新展开和写后刷新要覆盖已加载的可清理项，可按可见页和游标分批重拉。不要用第一页缺席推断已清理。原生 recent、待弹项和紧急标记同理，超出 100 条要分页或按 ID 复查。避免旧记录滑进第一页后当新事件再弹。
- [ ] **统一点击**。每次点击先核对最新记录，按 §3.1 构造目的地。原生通知、APP Activity、Web 铃铛和卡片用相同的到达判据。`notify_clear_recent` 只是清本机最近提醒，若作为产品的“清理”入口，须逐条调用相应服务端操作并保留失败项。批量清理跳过待答的 `input`。
- [ ] **定位单条提问**。`App/src-tauri/src/notify/model.rs` 的 `MessageRef.record_id` 只用于本机判断已读，序列化时跳过。`App/src/features/notify/types.ts` 的消息目标、`openService.ts::openAlert` 和 `Desktop/shared/activity/model.ts::messageSessionPath` 目前只定位会话。为单条 M1 在 Rust、TS 和路由间透传或按问题关联查回接收人侧 `msg_id`，以 `messageId` 打开原消息。会话汇总仍可只打开会话，不把最新一条消息当成原问题。
- [ ] **验证刷新**。同时打开 Web 和 APP，记录同一 ID 的 `get/list/summary`、卡片、Activity、托盘 recent 与原生提醒。断开一端，在另一端依次已读和清理，重连后旧页及未读都要收敛。原生平台不支持撤回时注明局限。Web 页内提示若尚无入口，复用上述增量数据，宿主已承担系统弹窗时不重复弹。

### 6.2 T1 先跑通，T2 按业务开放

**首条链路（建议）**　普通文件下载已有可精确打开的 Task Center 页面，也能暴露终态重复提醒问题。`kernel/buckyos-api/src/task_mgr.rs` 的 `download/v1` 是 schema ID，通知版 **schema_version 为 2**，`presentation_schema.system_notify=progress`。`Desktop/shared/activity/tasks.ts` 拉取进度和终态，`App/src-tauri/src/notify/core.rs::task_alerts` 与 `model.rs::finished_tasks` 会为标记 `progress/completion` 的任务生成本地成功或失败提醒。这条路径本身没有 `notify_id`。

- [ ] 在 `frame/control_panel/src/download_mgr.rs` 跟踪 `handle_download_create → create_notify_download_task → run_download_task`。普通下载的 `download_failed` 和 `recover_interrupted_downloads` 的 `download_interrupted` 共用一次终态处理。只在 TaskMgr 确认 `Terminal + Failed` 后按 §5.1 发给 `creator.user_id`。请求超时先重读任务，未成功提交、取消、仍将重试都不发。`model_apps.rs::create_download_task` 也用同一 schema，含 `install_task_id` 的权重子任务交给安装流程归并。
- [ ] **明确哪个入口负责最终提醒**。建议给试点任务单独声明可识别的终态通知策略，若改已发布 schema 用新 revision，同步注册与旧任务读取。Web 和 APP 在运行中继续展示进度，终态只由服务端 `notice` 提醒。切换以任务创建时的策略为准，不能等通知到达才删已经弹过的本地提醒。未迁移任务按旧路径展示。处理好新旧客户端共存并记录尚会重复的版本组合。
- [ ] **补偿**。用原业务终态和稳定 key 恢复“失败已提交、发通知前进程退出”。重启能找回待发事件，同 key 续发。投递失败不改写任务结果，重发不重跑下载。只扫未结束任务的现有恢复逻辑不覆盖这一窗口。限制补偿起点，升级不重播历史终态。
- [ ] **T2**。普通文件下载成功默认不弹，成果在任务中心可查。重要成功须逐类列出业务条件、接收人、结果引用和复现步骤。可先以用户明确等待的大文件下载作为联调样例，验证 `Succeeded`、成果可访问和 `unread_only` 行为。未确认资格条件前不把全部 `Succeeded` 纳入。失败和成功基于同一次执行互斥，用户新建重试任务独立计算。

### 6.3 M1 把问题送进普通 IM，保留一次作答

**现有调用链**

1. `tools/buckyos-agent/commands/ask_user.ts → lib/ask.ts`。`askCall` 读取 `XLLM_RUN_ID/XLLM_CALL_ID` 和可选 `OPENDAN_SESSION_ID`。`askNotifyRequest` 组装 `input + timely`，键为 `ask:<run_id>:<call_id>`，默认 3 小时过期。`askUser` 直接经 WebSDK 发给 msg-center，`askResult` 返回 `pending_reason=user_input` 和 `task_id`。该直连请求只带调用和会话引用，不能假定走过 Rust 的 `complete_notify_source`。
2. `frame/msg_center/src/notify.rs` 的 `continue_send` 创建任务并授权、写 `home`、调用 `plan_copies/send_copy`，投递成功再 `write_observation`。`timely` 取匹配的来源会话和默认会话，按会话去重。`default_session.rs::default_conversation` 可选中 Tunnel，路由不可用才回退 native。`home` 初始已读也无法关闭一个仍在等待的 `input`。
3. `frame/lib_opendan/src/bridge/msg.rs` 收 `buckyos.notify.delivered`，由 `notify.rs::notify_event` 写入会话背景。`frame/opendan/src/notify.rs::watch_answers` 通过列表、TaskMgr 事件和复查唤醒等待者。`frame/agent_tool/src/tasks_zone.rs` 读任务结果。`frame/lib_opendan/src/runner/goal.rs::questions_to_user` 还有独立的 Goal 提问路径，`question_key` 由 Goal ID 与问题文本摘要生成。

**建议改法**

- [ ] 单独标识 Agent 的新提问。保留一份内部 `input` 关联、任务、授权和过期处理，投递设为 `conversation_only`。不写 `sysnotify:*` 的 `home`，不生成 `MsgObjKind::Notify` 会话副本。改由已验证 Agent 身份向一条 native 会话发普通 `Chat`，优先发起问题的可用私聊，找不到则取本地默认会话。若默认或来源是已配置的外部 Tunnel，按 IM 路由另投该端，仍须保证站内可答。不要把私密问题自动广播到所有会话或群。
- [ ] 固定提问与投递关联。记录 `notify_id ↔ task_id ↔ Agent 会话/turn/call_id ↔ 用户侧 sessionId/messageId`。按问题与目标会话设幂等键。`Conversation.session_id` 属于 Agent 收件箱，不能直接充当用户侧会话 ID。native 正文包含可读问题、选项和可恢复定位信息。外部文本链接以同一问题为目标。`home` 为空时补 `MessageHubLink` 解析，不能继续只取 `home.msg_id`。投递失败可恢复，禁止静默留下无入口的等待任务。
- [ ] 过滤需覆盖服务端列表、摘要、Web、Activity、APP 轮询，不能只藏卡片。建议普通 `notify.list` 在分页前排除新 IM 问题，`notify.summary` 使用相同范围。增设经授权的查询选项供等待者读取，`notify.get` 仍按权限可取。`frame/lib_opendan/src/notify.rs` 的 `ZoneNotify.list` 当前只返回 `items`，需保留游标或在封装内按需翻页。同步修改 `watch_answers`、`lib_opendan/src/runner/reports.rs::questions_of`、`opendan/src/browser/sessions.rs`、`Desktop/app/agent-browser/home/services.ts`、CLI 和相关 Goal 查询，验证分页与重启后仍能发现未答和已关闭的问题。
- [ ] 复用 `Desktop/shared/messagehub/msgobj.ts` 的 `messageAgentAsk/agent_ask.answer` 和 `components/conversation/history/AgentQuestions.tsx` 做选项、自由文本与历史展示。现有 `messageNotify` 只识别 `kind=notify`，发送一条聊天回复本身并不会提交 TaskMgr。首轮让明确的选项/文本提交复用 `answerNotify`，校验问题归属和选项，CAS 只允许一次成功。聊天或 Tunnel 代答保留 `runner/assembler.rs` 的 `UI_NOTIFY_RULE` 与 `agent-session notify show/answer` 关联，歧义时先确认问题，不把普通聊天自动当答案。
- [ ] 已读与已答分离。已答、忽略、过期、停止或撤销后所有端关闭作答控件，迟答展示已有结果。保留投递/关闭背景事件供 Agent 识别问题，不重复开启 Turn。并发作答、同 call 重放、进程重启、重复同文新问题都要测。核对 Goal 相同文本是原问题重试还是新实例。Agent Browser 的接管归还、旧版 `input`、普通应用审批和 `owner_host.rs` 的 `ask` 明确回归，不做全量替换。

### 6.4 A1/A2 由运行时报告故障

| 判断位置 | 应发 | 不能据此发 |
| --- | --- | --- |
| A1　`kernel/buckyos-api/src/aicc_client.rs::AiccErrorCode`、`frame/lib_opendan/src/runner/outcome.rs` | 最终 `kind=ai_quota` 且 `refusal=quota_exhausted` 或 `credit_insufficient`。区分时间窗限额和 Credit 余额，用量或余额入口分别处理 | `quota_unavailable`、`resource_not_permitted`、`attribution_unavailable`、运行预算 `budget_exhausted` 均不能直接称为额度耗尽 |
| A2　`runner/retry.rs::on_retryable`、`runner/outcome.rs` | 对已确认的模型服务不可达，重试用尽且工作中断。`provider_unavailable + retries_exhausted=true` 是判断入口 | `Retry::Scheduled`、仍可切换模型、切换成功、子调用失败但父任务继续、用户停止。当前重试分支还包括取消和运行时错误，要保留原始结构化原因再分类 |

- [ ] **发送位置**。`commit_run_end/close_open_turn` 记录最终状态，`runner/turn_task.rs::close_turn_task/flush_turn_tasks` 经 `frame/opendan/src/tasks.rs::TurnTasks` 上报 `opendan.agent_turn/v1`。任务输入已有 `agent_did/session_id/turn`，错误详情随 `runner_fail` 提交。建议在可信系统侧核实任务类型、实际执行者、绑定 owner 和终态后发 `center_only` 的 `notice`。若由 OpenDAN 上报，服务端要验证绑定与业务事实，不能给任意 Agent 声明系统故障的权限。`ZoneNotify.send` 默认仍以 Agent 发，直接套用会再次产生会话副本。
- [ ] **一次中断一条**。用原始失败 Turn 的 `agent_did + session_id + turn + recipient` 建稳定键，任务、子 Work、父会话和 T1 传同一故障引用，仅一层发。先持久化终态，再在锁外投递，失败可补偿。`after_run_end` 的副作用不会由 reconcile 自动重放。恢复后新 Turn 再失败允许新通知。没有绑定任务的会话用实际 Turn 关联，独立开发模式无 Zone 时保留本地记录。
- [ ] **替换重复提示**。现有 `frame/opendan/src/ui.rs::MsgCenterSink::compose` 会对失败的用户 Turn 或占位回复发模板文本。核对 `runner/outbound.rs::queue_reply` 的占位收尾和子会话转述。只对本批已接管的中断改成状态行，已有占位要结束。A1/A2 以外的失败、正常答复与 `opendan.route_fallback` 保持原语义。不要将计费详情、Provider 原始响应或诊断地址发到群、Tunnel、锁屏和模型上下文。
- [ ] **灰字和模型历史同源**。`runner/outcome.rs` 已写 `WorklogBody::Outcome.error` 和 `TurnEnded`，`runner/history.rs` 会生成 outcome 摘要与 Turn 状态。优先由同一条脱敏中断记录提供时间、原因码、任务和故障引用。`Desktop/shared/messagehub/msgobj.ts::isStatusMessageObject` 与 `components/conversation/history/data-source.ts::appendMessageEntries` 支持 `ui_item_kind=status` 的行，需补从有权访问的历史到时间线的映射。仅设前端标记不能阻止邮箱计未读。避免再走普通 IM 或创建第二条系统通知。
- [ ] **验证上下文**。Work 有父 UI Session 时按真实来源投影一次，复用父会话已有的结果回传，缺少关联时不猜默认聊天。断开 LLM 后通知和灰字仍落地，恢复后检查下一次 `build_chat_history` 的实际输入、重启与历史压缩。用户要求“继续”时先查任务是否已完成、取消或被替代，再决定下一步。

### 6.5 S/H/W 社交和协作

**S1/S2 好友**

- [ ] `frame/msg_center/src/friend_service.rs` 的 `accept_friend_message` 已区分 `Mailbox/Control/Drop`。新待处理申请有 `buckyos.friend` 的 Operation 消息。`Desktop/app/messagehub/conversationCards.tsx::FriendRequestMessage` 已支持接受、忽略和撤销。建议 S1 用 `notice` 导航到原申请卡片，或给 `my-network/launch.ts` 与 `launchPath.ts` 增加按 `request_id` 定位。操作仍走 `respond_friend_request`。原卡片保留，申请的弹窗、Activity 和未读只能有一个来源，先测现有 IM 计数再决定抑制点。
- [ ] S2 取已提交的关系变更。处理 `respond_friend_request`、收到 `FRIEND_ACTION_ACCEPT`、交叉申请自动成为好友等分支。建议先通知原申请人。按接收人、对方 DID、申请 ID、事件种类去重。忽略、撤回、过期、黑名单、已成好友的重投与 Zone 通讯录初始化不能当新增。点击旧申请重新读状态，已处理项禁用操作，避免把审批状态等同于已读。

**H1/H2/H3 Home Station**　以下文件相对 `frame/homestation/src/`。`lib.rs` 的 `Station::notify` 只给非 Agent 站点的 `cfg.user` 发，`notify.rs::SystemNotify` 目前固定指向 `/homestation`。扩展已有 `Notifier` 和测试用 `RecordingNotifier`，让每次调用传入类型、级别和可验证目标。

- [ ] H1/H2 的来源是被关注方 `ingress.rs::ingest_follow/ingest_head → set_follower`。`sources.rs::publish_follow` 支持声明、恢复和撤回。收件方在事务内比较新旧状态，提交后仅对有效的首次关注、重新关注和 `Active → Withdrawn` 发送。键含接收人、关系 entry、对应状态变更序号。声明先到可能先写 `Active, seq=0`，Head 后到的相同状态不能再发。覆盖 Head 先到、迟到、重复和缺失。没有可靠撤回事实就不发 H2，不能用列表差异或本地取消订阅推测。
- [ ] H3 取 `ingest_feed` 对自己内容收到的有效评论，结合 `comment_target_key/own_version`、可见性、评论开关和类型判断。首轮建议只接文字评论，排除本人、点赞、编辑和重复 Push/Pull。与 `mentions.rs::note_mention` 按同一评论和接收人合并，保留提及列表，弹一次。扩展 `Desktop/app/homestation/launch.ts` 与窗口解析，传目标内容 ID 和评论 ID，加载后展开定位。H1/H2 用关系资料，定时发布失败用草稿 ID，均不能停在首页。

**W1/W2 AI Workspace**

- [ ] 复用 `frame/aiworkspace/store/src/notices.rs::untold_comments` 和 `server/src/notices.rs::tick → workspace_tick → comments → comment_notice`。目前每分钟扫描，首见从当前 head 起，发送间隔 5 分钟，跳过超过 24 小时的旧评论。已有 `concerns` 合并创建者（含记录作者或 owner 兜底）与同一目标、同一 record 的早期评论者，服务端补 @、排除本人，并用 `account/readable_comments` 再鉴权。保留这些约束及待办、日历提醒的独立处理。
- [ ] 保留命中原因。作者、明确回复、@ 优先 W1，其余有效参与者为 W2。若数据无法证明是直接回复，不能把同一目标上所有历史参与者都升为 W1。建议按原设计先覆盖整个 Workspace 中仍可读的新评论。仅在成功发表评论后取得资格，以提交顺序判断，避免同一批里较晚加入的人收到较早评论。重启后仍能恢复资格，退订、退出或撤权立即重算。
- [ ] 现有 `tick` 只从 `subjects` 中选 `kind=user` 的本地账号。邀请链接只是访问方式。已登录且可解析到本地账号的参与者可以投递。匿名 guest 的昵称、外部 DID 和分享链接都不能冒充本地 `to_user`。没有可靠映射时不发、注明覆盖缺口，跨 Zone 触达另议。每个接收人单独鉴权，禁止用另一人的可读摘要。
- [ ] 当前按人合并多条，键 `aiws:comments:<ws_id>:<首条 annotation_id>:<user>`，跨页面时可能只剩 Workspace 入口。建议保持扫描节奏，逐评论逐接收人生成可定位记录，用同一个键格式和该条 `annotation_id`。W1/W2 取优先级后再发，类型不入键。旧批次不重放。展示时可合并弹窗，展开仍能选中每条。部分失败不得跳过未发项或重发已成功项，覆盖 `comments_told` 前后崩溃。
- [ ] `link` 复用 `server/src/pages.rs::page_url`，已有 Surface 的 `id` 及 `block/record/occ`。建议追加 `annotation` 参数，同时修改 `Desktop/app/aiworkspace/links.ts::targetQuery/targetOf`、`standalone/StandalonePage.tsx` 和评论面板 `ui/shell/AnnotationsPanel.tsx`。页面完成加载后展开评论并高亮。窗口复用时也要响应新参数。无公开基址、评论已删或撤权时回到有权查看的位置，明确说明未定位，不能自动确认。

### 6.6 接入台账与扩展顺序

本表是静态核对结果，§6.1–6.5 给出主路径的具体函数。每次接入记录实际事件名、发送主体、key、接收人、目标、策略、测试名和结果。同一服务多种事件分行维护。

| 来源 | 事件及当前证据 | 状态与后续核对 |
| --- | --- | --- |
| Ask User / Goal | M1　`ask.ts` 的 `ask:<run_id>:<call_id>` 和 `runner/goal.rs` 的 `goal:<id>:q:<摘要>` | 已有答题任务，待切普通 IM。保留 Agent Browser 等等待者 |
| OpenDAN | A1/A2　`runner/outcome.rs`、`opendan/src/tasks.rs`、`ui.rs` | 已有失败分类、任务和回复，待补系统单发及会话状态行 |
| control-panel | T1　普通 `download/v1` 失败和重启中断 | 已有任务投影，按 §6.2 试点 |
| control-panel | T2　用户等待的重要下载成果 | 资格待定，未列入前普通成功不弹 |
| msg-center | S1/S2　`friend_service.rs` 收申请与关系确认 | 已有关系协议和申请卡片，待接去重、跳转 |
| Home Station | H1/H2　`ingress.rs` 的关注状态变化 | 有接收路径，撤回可靠性待双端验证 |
| Home Station | H3　`ingress.rs` 评论，`mentions.rs` 已发 `mention:<obj_id>` | 待扩展非提及评论与合并规则 |
| AI Workspace | W1/W2　`notices.rs` 评论 | 已有聚合通知，待补参与范围、单条定位与策略 |
| Home Station | T1　`drafts.rs::publish_due_drafts` 的 `draft-failed:<id>:<scheduled_at>` | 已发，补接收人隔离、草稿定位及失败补偿 |
| OpenDAN | T1　`frame/lib_opendan/src/sync.rs::tell_owner` 的 `sync:<task_id>:<run_id>` | 已有认证失败、连续失败提示，保留抑制条件，定位数据源 |
| OpenDAN | `frame/opendan/src/loader.rs::mark_runtime_sessions/tell_interrupted` | 已有运行环境异常和重启中断。与 A2 区分，定位受影响的会话 |
| Goal | `frame/lib_opendan/src/host/goals.rs::send_notify/session_ended/tell_failing` | 检查脚本产物、Goal 停止和连续失败分开对待。已有 A1/A2 时不再重复报同一故障 |
| AI Workspace | `server/src/notices.rs::reminder_notice` | 已有待办、日历提醒，保留到期与 `occ` 定位，评论改造做回归 |
| control-panel | `frame/control_panel/src/exclusive_invite.rs` 的 `exclusive-invite-resend` | 已发给签发人，补申请对应的邀请管理页，禁止在通知中带登录链接 |
| node-daemon | `kernel/node_daemon/src/domain/runtime.rs::notify_owner` | 已有域名凭据与证书异常，保留故障周期去重，补对应设置入口 |
| Agent 工具 | `frame/agent-did-object-lib/src/owner_host.rs`、`frame/lib_opendan/src/xagent_cli.rs` | `owner` 动作与显式 `notify send` 另有调用方。保留授权、幂等和旧链接，不能按 Agent 身份全部切换为 M1 |
| 其余模块 | 从 `src/bucky_project.yaml`、`src/Cargo.toml` 和应用注册清单继续核对 workflow、NFS、local-models、repo-service 等 | 尚未逐项验完。查业务终态、任务 schema、脚本及直接发送点。只需日志或前台临时提示的写“无需系统通知”和理由 |

## 7. 如何验收

### 7.1 场景与可检查结果

使用两个本地账号、同一账号的 Web 和 APP，另备可离线的移动端。先记角标基线。每次记录脱敏的 `Zone/用户、业务 key、notify_id、task_id、sessionId/messageId` 中实际存在的字段，并分别检查接口和 UI。没有该类记录时也要能证明数量为零。

| 用例 | 操作 | 通过标准 |
| --- | --- | --- |
| T1 闭环 | 让普通下载失败，重复处理同一失败，重启服务。分别从 Web 铃铛和 APP 原生提醒进入 | 同一接收人只有一个 `notify_id`，`notify.open` 增 1，IM 未读不变。每端最多一次提示，精确到同一 `taskid`。成功打开后恢复基线，保留历史。清理后两端移除，任务仍可查 |
| T2 与普通任务 | 模拟已纳入的长任务成功、普通成功、取消、失败后新建重试 | 仅合资格的成功产生 `normal`，读后从 Activity 消失。普通成功、取消不弹，新执行有独立 key。进度不会因去重消失 |
| M1 可达 | 未配 Tunnel、默认 Telegram、Tunnel 不通各试一次。后台 Work 和 Goal 分别提问。在同一会话追加一条新消息，再点原提问的单条提醒 | 定位到原问题。站内一条可答问题，按路由投递外部渠道。初始站内未读按 IM 增加，中心增量为 0。读过未答、重启、再打开仍能回答 |
| M1 并发 | 两端同时选不同答案，同一 call 重放，分别测试自由文本、忽略、过期、停止 | 同一问题一个 HumanSet 任务，只有一次结果提交生效，另一端展示真实结果，原等待者正确继续或结束，其他问题不受影响 |
| A1/A2 | 注入 `credit_insufficient`、`quota_exhausted`、可达性重试耗尽。再跑一次瞬时失败后成功、无权使用模型、主动停止 | 前三项每次中断一条故障详情、一行相关会话灰字、零额外 IM 未读。后三项无误报。LLM 不可用时也可发送，普通用户和群无敏感详情 |
| 恢复继续 | 故障后重启，修复后说“继续”，另开无关会话 | 实际送给模型的历史含简短中断原因和关联。先读当前任务状态。无关会话不注入，诊断按权限读取 |
| 状态与分页 | 造超过 200 条记录，含同毫秒、整页隐藏、旧页已读项。手机离线期间 Web 读后清理，再让旧请求迟到 | 旧页不复活，重新登录/切 Zone 无串号。已读和清理后不补弹。摘要分项与完整分页结果一致。`hidden` 不进 Activity，保留项仍可从中心查 |
| 定位与回退 | 热启动复用旧窗口、冷启动、Jump 唤起、无客户端、登录中断、无回执、目标被删及越权链接 | 正常路径到同一对象，无重复窗口或循环。失败可重试且不误记已读，过期点击不恢复待办。浏览器和原生入口分别实测 |
| S1/S2 | 同 Zone、跨 Zone 申请，重投、交叉申请、接受、撤回、忽略 | 一份申请入口，原操作有效且不会因已读被接受。确认后仅一次关系变更，旧卡片显示终态 |
| H1–H3 | 关注、Head 乱序和重放、撤回、再关注。同一评论经推拉到达且 @ 作者 | 每次有效变化各一条，无法证明取关时无 H2。评论只提醒一次，点击展开原评论，清理不删内容 |
| W1/W2 | 邀请进入、只读、首次评论、跨页新评论、直接回复和 @ 同时命中、撤权、匿名同名、批次部分发送失败 | 只读无订阅，参与后只收有权限的后续评论，W1 优先。多接收人各自一份、互不影响。每条能定位，重试不吞新评论，撤权后不再发送 |
| 权限和兼容 | 未声明、禁用、越级、跨用户、伪造系统事件或目标。旧 `notice/input` 缺新字段 | 非法发送无副作用。旧卡片可查可答，开关仍有效。旧版本存量、升级中断与回放都能按 §5.3 验证 |

### 7.2 回归入口

以下为后续实现时的命令，按涉及模块选择。现有测试只覆盖部分行为，先添加上表缺失的断言。更新原本断言“两个卡片”或“单批一条”的测试时，保留旧协议用例，另建新模式用例。

**在 `buckyos/src/` 执行**

```bash
cargo test -p buckyos-api msg_notify -- --test-threads=1
cargo test -p msg_center test_notify -- --test-threads=1
cargo test -p msg_center test_contact_network -- --test-threads=1
cargo test -p control_panel download_mgr -- --test-threads=1
cargo test -p task_manager -- --test-threads=1
cargo test -p libopendan --test notify --test retry --test turn_task --test goal_session -- --test-threads=1
cargo test -p opendan --test loader -- --test-threads=1
cargo test -p homestation --test compose --test sources --test interactions -- --test-threads=1
cargo test -p aiworkspace --test notices -- --test-threads=1
deno test frame/jump/jump-core.test.js
(cd tools/buckyos-agent && deno test -A lib/ask_test.ts)
```

**前端与客户端**　先确认消费到本次 SDK 和共享源码。`tools/buckyos-agent/deno.json` 引用已构建的 SDK 分发包。Desktop 与 APP 的 `pnpm build` 会运行 `pnpm update --no-save buckyos`，不要把发布包的结果当成本地 SDK 联调证据。

```bash
# buckyos-websdk/
pnpm exec jest --runInBand tests/msg_center_client.test.ts tests/open_app.test.ts tests/hybrid_sso/fixtures.test.ts

# buckyos/src/frame/desktop/
pnpm check
deno test -A --no-check --config tests/datamodel/messagehub.deno.json tests/datamodel/activity.test.ts tests/datamodel/messagehub-notify.test.ts
pnpm exec playwright test pages/messagehub-notify.spec.ts pages/messagehub-deeplink.spec.ts pages/open-app.spec.ts pages/task-center.spec.ts flows/mobile-tray.spec.ts

# BuckyOSApp/
pnpm exec vitest run src/features/activity/view.test.ts src/features/content/openService.test.ts
cargo test --manifest-path src-tauri/Cargo.toml --lib notify -- --test-threads=1
```

优先在 `frame/msg_center/src/test_notify.rs` 扩展 `levels_decide_copies_and_where_unread_lands`、`the_summary_counts_open_notifications_and_unread_messages`、`an_interrupted_send_resumes_with_the_same_key` 相邻场景。`frame/opendan/tests/loader.rs` 已有额度拒绝、子会话失败和问题关闭测试。`frame/aiworkspace/server/tests/notices.rs` 已有作者、记录、权限与聚合测试。核对测试过滤命中数量，零用例不算通过。

### 7.3 每批交付

- 在 §6.6 回填实际协议、源文件与函数、测试名和证据。列出已运行命令、失败与未测项。按“已核对源码 / 已实现待联调 / 已验证 / 无需通知”更新，逐平台注明。
- 真实 Zone 联调前在 `buckyos/` 执行 `uv run src/check.py`，确认已激活且相关服务可用。单测、mock UI、真实 Zone、外部 Tunnel 和各宿主系统分别记录。特别注意 `App/src-tauri/src/notify/alerts/ios.rs` 目前 `show` 直接返回成功且未实现权限请求，iOS 应用内同步和系统弹窗必须分开验收。Android 要覆盖后台服务，桌面区分 macOS、Windows 和 Linux。
- 涉及公开协议时同步设计、SDK 中英文文档和消费端。M1/A1/A2 同步检查 `tools/buckyos-agent/readme.md`、`apps/jarvis_agent/agent/` 下相关 behaviors、`cmd_skills/ui_core`、`cmd_skills/owner` 与 `goal_skills/goal_delivery`。修改生成源，勿只改 `dist/rootfs` 副本。
- 灰度先升级读取和展示，再启用新来源。回退时停止新事件切换，保留已有问题及新旧记录的读取和回答能力。不能重置已读、清空库或靠重发历史来修复。

## 8. 仍需产品决定的事项

| 待定项 | 决定前的联调默认值 |
| --- | --- |
| 网页已关闭且无外部 Tunnel 的关键提问 | 保证站内未读、可找回、可作答。暂不承诺离线推送 |
| 主 Agent 主动感知的系统组件范围 | 只自动记录当前任务链的中断，其他故障按授权主动诊断 |
| Jump 正式路径、部署与外部回执 | 复用 `app.open` 和现有 Web 地址。无法确认到达时不自动标已读 |
| 权限细分、等级上限、保留期、重要长任务名单 | 先用 §4.2 和 §5.2 的建议，不自行增设删除期限或通用时长阈值 |
| 参与后关注范围、退订和外部访客 | 本地可识别账号按 Workspace 可见范围试验，撤权即停。外部身份无可信映射不投递 |
| 尚无原生提醒能力的平台 | 先保证 APP 内状态和导航，系统权限、展示及撤回单列交付状态 |

决定变化时同步更新事件表、发送规则、台账和验收用例。
