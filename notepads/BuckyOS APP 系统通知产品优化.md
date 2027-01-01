# BuckyOS APP 系统通知产品优化

本文供 CodeAgent 在现有实现上逐步接入系统服务和应用。首批目标是让同一件事只提醒一次，已读状态跨端同步，点击后能直接找到处理位置。

**状态（2026-12-11）**　核对基线为 `buckyos@e17a24fe4`、`BuckyOSApp@78b670e`、`buckyos-websdk@48484e3`。三个仓库已实现 `buckyos://app.open`、绑定 Zone 的 Jump 和网页回退。通知的目标选择、到达后已读和跨端清理尚未统一。下文“已有”指源码现状，建议与清单是待交付项，本次验证范围见 §7.2。

**本轮交付**　以上为实现前基线。实际接入、回归结果和待联调项见 §6.6.1，§7.2 保留基线与复测入口。

**实施顺序**　先按 §3 复用现有导航，用 T1 的一次普通文件下载失败串起 Web 铃铛、APP Activity、原生提醒和浏览器链接，再接 M1 和 A1/A2。§4 列事件与点击目标，§5 说明数据与权限，§6 按调用点拆任务，§7 给出验收方法，§8 保留待决项。

**路径**　下文 `kernel/`、`frame/`、`tools/`、`apps/` 相对 [buckyos/src](../src/)，`Desktop/` 指 [frame/desktop/src](../src/frame/desktop/src/)，`App/` 指同级 [BuckyOSApp](../../BuckyOSApp/)，`SDK/` 指 [buckyos-websdk](../../buckyos-websdk/)。现有契约见 [System Notify](<../design/message_hub/System Notify.md>) 和 [应用通知 SDK](../sdk/zh_CN/app-notify.md)。系统通知中心沿用 MessageHub 的“系统通知”分类会话和详情卡片。

## 1. 先决定一件事由谁通知

| 发生了什么 | 由谁告诉用户 | 用户在哪里接着处理 |
| --- | --- | --- |
| Agent 后台工作需要用户回答、确认或作决定 | Agent 通过普通 IM 消息发起 Ask User | 回到原问题，回答后继续任务 |
| 用户额度耗尽或 LLM Provider 不可达，Agent 已无法组织回复 | 运行时或相关系统服务产生系统通知 | 受影响的用户查看中断原因和处理入口 |
| Provider 自己的账户余额耗尽 | AICC 已按 Provider 实例通知 Zone owner | owner 查看通知并按需前往服务商余额页 |
| 应用后台任务失败，或重要的长任务成功 | 负责该任务的服务产生系统通知 | 查看失败原因、重试入口或任务成果 |
| 好友、关注、评论等社交与协作事件 | 业务应用按事件确定接收人，申请发送系统通知 | 打开对应关系、内容或评论 |

### 1.1 Agent 主动说话，沿用普通消息路径

凡是 LLM 已经能够处理并以 Agent 身份告诉用户的内容，原则上都可以走 Message Tunnel。Ask User 即使很紧急，也仍是普通消息。沿用 Default UI Session 和已有消息路由，配置了 Telegram 等 Message Tunnel 的用户可以通过相应渠道收到消息。保留原任务和原会话的关联，用户应能回到需要回答的位置。

**核对结果**　`tools/buckyos-agent/lib/ask.ts` 的 `askUser` 一次调用 `notify.send` 就能产生两处展示。msg-center 写分类会话主记录，又可向 Agent 会话投递副本。两处都是 `kind=notify`，同一个 `notify_id` 还关联着等待用户回答的任务。问题也可附带 `--link` 或 `--browser`，供用户查看或操作相关页面。改投普通 IM 时要保留这个入口和等待、恢复能力，见 §6.3。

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

**跨端规则（目标）**　同一接收人的同一条提醒在 Web、桌面 APP、移动 APP 上共享已读和清理状态。普通消息提醒也遵循这一原则。一个端显式标记已读或确认到达目标并写回后，其他端应更新未读数、角标和列表。清理后，其他端不再展示该提醒。其他接收人的状态互不影响。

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

## 3. 用现有 `app.open` 打开通知目标

**投递时已经确定了接收人和所属 Zone。** 先确定用户要看的对象，再按入口选择打开方式。比如同一次下载失败，点任务提醒要看到失败的任务，点“查看通知”要看到通知卡片。两者都可用 `app.open`，无需新增通知专用的 action 或 Jump 页面。

| 点击入口 | 本轮采用的打开方式 | 回退与限制 |
| --- | --- | --- |
| APP Activity、原生单条提醒、APP 内的 WebView | 按提醒所属 Zone 在宿主内打开，复用合适的窗口并定位对象 | 失败时保留原提醒和重试入口。汇总提醒只打开 Activity |
| 浏览器中的通知、外部 Tunnel 文本或二维码 | 优先使用目标 Zone 的 HTTPS Jump（U1b）。页面加载时尝试唤起一次，提供“用 BuckyOS 客户端打开”和“在浏览器中前往” | 用户可在同一 Zone 用网页继续，回退页不再自动唤起 |
| 明确选择客户端，且无需网页回退 | 直接使用 `buckyos://app.open`（U2） | 客户端找不到对应 Zone 时提示用户，禁止改用默认 Zone |
| 仅需网页、用户选择留在 Web，或该 Zone 尚未部署 Jump | 直接用可访问的 Zone 页面（U3）或已有站内地址 | 保留登录后的原目标。无法确定主机时只保留站内入口 |

公共 Jump（U1a，`https://jump.buckyos.org/go/…`）只为未绑定的 `app.install`、`file.saveas` 意图选 Zone。公共入口拒绝 `app.open`。Android App Links 认领的是公共域名的 `/go/`，通知的 U1b 仍由浏览器打开。按 [Jump 部署记录](../src/frame/jump/README.md#首次发布记录)，公共站点和本地测试 Zone 已部署。其他 Zone 要分别确认 DNS、证书、网关和静态资源，不能因公共站点可用就切换外发链接。

### 3.1 同一目标在各端的地址

| 用户要看的对象 | Desktop 站内地址 | `app` | 应用内 `path` |
| --- | --- | --- | --- |
| 通知详情或旧版待答卡片 | `/messagehub?notify=nt-123` | `messagehub` | `/?notify=nt-123` |
| 用户会话中的一条消息 | `/messagehub?entityId=…&sessionId=…&messageId=…` | `messagehub` | `/?entityId=…&sessionId=…&messageId=…` |
| 下载失败的任务 | `/taskcenter?taskid=t-42` | `task-center` | `/?taskid=t-42` |
| AI 额度、用量或 Provider 设置 | `/app/ai-center/credit`、`/app/ai-center/usage`、`/app/ai-center/providers` | `ai-center` | `/credit`、`/usage`、`/providers`，按登录人权限展示 |
| 关系资料 | `/app/my-network?entity=…` | `my-network` | `/?entity=…`。`/requests` 只到申请列表 |
| Agent 浏览器当前页 | `/?agent_browser=…&mode=page` | `agent-browser` | `/?agent=…&mode=page`，注意参数名变化 |

**以通知卡片为例**　用 [WebSDK 的登记表](../../buckyos-websdk/src/invoke.ts) 生成三个入口。传入未做外层编码的 `path`，由 SDK 编码。业务参数用 `URLSearchParams` 组装。

```ts
import { buildJumpUrl, formatInvokeUrl, invokeToZoneUrl } from 'buckyos/invoke'

const targetHost = 'alice.example'
const target = { app: 'messagehub', path: '/?' + new URLSearchParams({ notify: 'nt-123' }) }
const jump = buildJumpUrl('app.open', target, { targetHost })
const client = formatInvokeUrl('app.open', target, targetHost)
const web = invokeToZoneUrl(client)
```

| 结果 | 地址 |
| --- | --- |
| U1b · `jump` | `https://jump.alice.example/go/app.open#v=1&app=messagehub&path=%2F%3Fnotify%3Dnt-123` |
| U2 · `client` | `buckyos://app.open?v=1&zone=alice.example&app=messagehub&path=%2F%3Fnotify%3Dnt-123` |
| U3 · `web` | `https://alice.example/app/messagehub?notify=nt-123` |
| Desktop 最终页面 | `https://alice.example/messagehub?notify=nt-123` |

- **主机与身份**　`targetHost` 取通知所属 Zone 的桌面主机名，不含协议、端口和路径。U1b 从主机绑定 Zone，fragment 里不得另传 `zone` 或 `choose`。桌面在 `sys.alice.example` 时，SDK 生成 `jump.alice.example`、`desktop=sys`，U2 的 `zone` 和 U3 主机均为 `sys.alice.example`。客户端用已登记主机匹配 Zone DID，`OpenAppRequest.zone` 填 DID。
- **地址转换**　`jumpToInvoke` 和 `invokeToJump` 在 U1b 与 U2 间转换。`invokeToZoneUrl` 生成 `/app/<app>` 加应用路径，`Desktop/app/standalone/StandaloneAppRoute.tsx` 再按 `address.ts` 转到已有专用路由。例如 `/app/task-center?taskid=t-42` 转到 `/taskcenter?taskid=t-42`。`zoneUrlToInvoke` 不识别 `/messagehub`、`/taskcenter` 等短地址，先按上表还原 `app/path`。不能把整个站内地址当作应用内路径。
- **对象定位**　`Desktop/app/messagehub/MessageHubLink.tsx` 的 `useNotifyLink` 通过 `notify.get` 取 `home.session_id + home.msg_id`。普通消息用 `app/messagehub/launch.ts` 的 `messageHubMessagePath`，`messageId` 取接收人侧的锚点消息 ObjId。邮箱 `record_id`、Agent 内部 Session ID 和 `notify_id` 都不能替代它。H3、W1/W2 还缺具体评论的定位，见 §6.5。
- **格式限制**　按 [外部调用协议 §2](../../BuckyOSApp/doc/BuckyOS外部调用协议设计.md) 和 `parseInvokeUrl` 校验。U1b 与 U2 各限 8192 个 UTF-8 字节，`path` 限 4096，`window` 限 512。U1b 的参数全部在 fragment 中。U2 的 `app.open` 只用 `v=1`、`zone`、`app` 和可选的 `path`、`window`，无外层 fragment。`window` 只用于选客户端窗口，网页回退不保留它。对象标识放在 `path` 内，禁止额外拼接回调地址、登录凭据、通知正文或完整报错。

### 3.2 点击、回退与已读

**当前行为**　msg-center 的 `notify_url` 生成 `NotifyView.url`，即上例中的最终页面，缺主机时返回站内路径。`notify_text` 的“处理”链接也用它。Web 铃铛通过 `notifyPath` 打开卡片。APP Activity 和原生通知通过 `openPreferred` 先试 `source.link`，无法打开才退到卡片。Activity 收到 `ViewInfo` 后就确认仍为 `open` 的 `notice`，原生点击处理没有这一步。通用深链接已经可用，这些入口尚未统一。

**本轮接入规则**

1. **先核对接收人。** 站内点击用提醒所属账号、Zone 和 ID 重读记录。外部链接由目标页在登录后按当前身份鉴权。取消切换或登录即停止，成功后只恢复一次原目标。旧提醒已清理、撤销或过期时不恢复待办。
2. **选定一个目标。** A1/A2/A3 先看通知详情，再去处理额度或 Provider 问题。T1 直达已核实的任务。新 M1 直达可答的 IM 消息，旧 `input` 仍可从卡片作答。站外网页只作为详情或消息中的显式链接。独立域名的 Workspace 保留原主机和对象路径，无法可靠转换时先打开通知详情。
3. **在打开或外发时生成链接。** 保留 `NotifyView.url` 的详情语义和 `source.link` 的业务语义。共享层 `usableLink` 和卡片 `safeLink` 接受站内路径与 HTTP(S)，APP 的 `openPage` 还要求 HTTPS 且属于该 Zone，页面须能在应用目录中解析。把业务链接改存为 scheme 或 Jump 会导致现有入口过滤或找不到目标。只允许与发送主体、事件和对象相符的目标，拒绝重复或越权参数。打开页面不执行答题、审批、支付、下载或重试。
4. **由能确认到达的一端写已读。** 详情型通知需实际定位并显示该卡片。业务直达需显示指定对象，并核对接收人和原 `notify_id` 后才可 `notify.ack`。例如 `taskid=t-42` 只标识任务，单凭它不能确认某条通知。当前 `app.open` 没有业务到达回执，无法关联时保留显式“已读”。发起端不根据唤起、失焦、窗口创建、`ViewInfo` 或超时推断成功。M1 用 IM 已读，`input` 的作答独立提交。
   > 2026-12-31：这一条已被 [system-notify-review-todo.md](system-notify-review-todo.md) §4 的规则 1 和规则 10 替换：告知的卡片显示约 1 秒后自动已读；从铃铛、提示、Activity 或原生提醒点开一条告知就算已读，不管去卡片还是业务页面，不再要求业务页面的到达回执。提问不变。
5. **定位失败允许重试。** 目标被删、权限变化或只打开应用首页时说明原因，提供仍有权查看的上级页面或通知卡片。业务跳转失败退到卡片时保持未读，防止卡片可见回调提前确认。网页回退不再次经过 Jump。

## 4. 首批通知对接表

编号仅用于关联产品规则、实现和验收。第 6 节列出实际调用点与接入进度。通用任务按服务和任务种类拆行，新增来源时同时维护两处。

### 4.1 触发条件、接收人和点击目标

| 编号 | 发送方与事件 | 接收人及触发条件 | 点击目标 |
| --- | --- | --- | --- |
| M1 | Agent 请求决策 | 需要作答的用户，产生新的 Ask User | 原会话的待答问题 |
| A1 | Agent 运行时报告用户额度或 Credit 不足 | 受影响任务的用户，模型调用已无法继续 | 本次错误详情及用量或余额入口 |
| A2 | Agent 运行时报告 Provider 不可达 | 受影响任务的用户，任务因此中断 | 本次错误详情及诊断入口 |
| A3 | AICC 报告 Provider 账户余额耗尽（已有） | Zone owner，该实例首次进入余额耗尽状态 | 通知卡片，可选的服务商余额页 |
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
| A3 | 错误 `timely` | Provider 实例与故障周期 | 服务商余额耗尽 | 是 | 保留 | AICC 发给 Zone owner |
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

- **同一故障由多层捕获。** A1 或 A2 已经解释了本次任务中断时，T1 不再重复弹一次。A3 由 AICC 统一发给 Zone owner，多次调用失败不逐任务再发余额提醒。若任务用户与 owner 不同，任务用户只看自己有权查看的中断信息。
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
| 现有 `NotifyView.url` 与 `NotifySource.link` | 前者指向通知详情，后者是可选的业务页面。按 §3 从可信目标派生 U1b、U2、U3，不增加三份 URL 字段 | 旧链接继续可用。服务端校验目标范围，客户端以最新视图为准。缺少有效业务入口时仍能查看详情 |
| 现有 `session_id/turn/call_id/goal_id/conversation` | 按原语义关联来源，M1 另保留接收人可用的 IM 锚点 | 不依赖可为空的 `home` 或 `source.link` 标识新问题，见 §6.3 |

**本轮字段映射**　`NotifySource` 增加表中的四个可选字段。复用 `row_json.source` 和已有投递记录，`NotifySource::delivery_mode/activity_policy` 按已校验的事件投影到 `NotifyView`，无类型的旧记录为 `standard + keep`。`NotifyView.question` 是收件侧消息锚点，`task_id` 仍指答题任务。普通列表在分页前排除 `conversation_only`，授权等待者用 `include_questions=true` 查询。未改 SQL 列、schema 13 登记和 worklog 必填结构，参与资格由原评论记录推导。

落字段前对照 [仓库约定](../AGENTS.md) 与 [触发规则](../harness/trigger_rules.md)。联动 Rust 类型、服务端编解码、WebSDK、Desktop 的 `shared/messagehub/msgobj.ts` 和 `app/messagehub/notify/model.ts`、App Rust 的 `NotifyItem` 与 TS 模型。协议保持旧请求和旧消息可读，既有字段不换含义。新客户端先能读两种数据，再开生产端。旧服务端未支持新行为时保持原投递，不能同时补发第二条。

**落盘检查**　`NotifyRow` 存在 `row_json`，即使不改 SQL 列也要检查格式。`kernel/node_updater/readers.toml` 当前 `msg-center` 登记 `rdb/msg-center/msg-center-main`、schema 13。先对照上一正式发布版。涉及已发布结构时，同一批改版本标记、登记和模块 reader，提供上一版转换、失败停止和回读测试，服务启动只读当前版本。Agent worklog、会话状态、Workspace 参与者记录也逐项核对。优先复用原业务记录、现有索引与恢复机制，新增持久数据先补模块数据设计。`Seen`、本地任务隐藏列表和页面缓存均可重建，不承担服务端已读或幂等职责。

## 6. CodeAgent 实施清单

按 §6.1 → §6.2 → §6.3/6.4 → §6.5 推进。先补通知目标和已读时机的用例，再改入口。现有 SDK、Jump 静态页、网关和客户端已经支持指定页面导航，本轮只接入通知。方框列出尚待验收的工作。

### 6.1 公共链路与三端状态

| 入口 | 已有实现 | 需要改的地方 |
| --- | --- | --- |
| Web 铃铛 | `Desktop/desktop/tray/trayRuntime.ts` 的 `startNotifies` 只拉 `open`。`TrayButtons.tsx` 的 `NotificationTray` 统一去 `notifyPath` | 维持未读快捷入口，接入 §3 的目标选择与显式已读/清理。保留项从 MessageHub 可回看，若 Web 提供完整 Activity 视图则同样使用下行过滤 |
| Activity 共享数据 | `Desktop/shared/activity/notifies.ts` 的 `NotifyPages` 分页读取所有状态，`feed.ts` 的 `ActivityFeed.publish` 和 `model.ts` 的 `mergeActivity` 合并通知、未读会话和任务 | 在共享层按 §2 投影。先用原始页维护游标和时间边界，再过滤展示。整页被过滤时仍能继续翻页。摘要与未读回退不能从过滤后的可见行数推算 |
| MessageHub | `Desktop/app/messagehub/notify/{api.ts,watch.ts,NotifyCard.tsx}` 读卡片、响应任务变动、轮询并提交答案。`conversationSource.tsx` 与 `api/store.ts` 处理可见消息 | `ack/dismiss` 的返回值同步给列表和角标。核对 `ConversationSurface.tsx` 的 `onVisibleMessages`，只给实际到达的目标回写。`input` 看过或滚出屏幕不能关闭 |
| APP Activity | `App/vite.config.ts` 通过 `@buckyos-desktop` 复用上述共享源码。`src/features/activity/useActivityFeed.ts` 监听唤醒和 `notify://changed`。`view.ts` 的 `rowActions` 对普通 `notice` 仅开放未读时的“已读” | 给 `open/read` 的保留型通知增加清理，`src/pages/main/Activity.tsx` 目前在返回 `ViewInfo` 时即 `ack`，改按 §3.2 判断。区分“全部已读”“清理提醒”和本地“移除已完成任务” |
| 原生提醒和托盘 | `App/src-tauri/src/notify/core.rs` 的 `Reader::poll` 读前 100 条 `open`、会话和任务。`model.rs` 的 `Seen/new_notifies` 首轮只建基线。`mod.rs` 的 recent 会移除已读 IM。`service.rs` 是 Android 后台路径 | 补齐已读/清理后的通知移除。`src/features/content/clientRuntime.ts` 的 `openAlert` 和 `openService.ts` 的 `openPreferred` 与 Activity 共用回写。汇总提醒只打开列表，不批量确认 |

- [ ] **刷新旧页状态**。`NotifyPages.refresh` 只补查旧页中的 `open`，旧页 `read → dismissed` 会漏。重连、重新展开和写后刷新要覆盖已加载的可清理项，可按可见页和游标分批重拉。不要用第一页缺席推断已清理。原生 recent、待弹项和紧急标记同理，超出 100 条要分页或按 ID 复查。避免旧记录滑进第一页后当新事件再弹。
- [ ] **统一目标选择**。在 `Desktop/shared/activity/` 复用 `notifyPath/taskPath`，按 §3.1 提供同一个对象的站内地址与 `app/path`，让 Web 和 APP 共用。以 `notify.get` 的最新记录为准，原生 `AlertTarget::Notify` 的 `link` 只是投递时的快照。校验 `Alert.account/zone` 仍对应当前身份，不能拿另一账号的登录态打开旧提醒。
- [ ] **站内打开**。沿用 `Desktop/app/openApp.ts` 与 `launchPath.ts`。APP 内的独立页面通过 `app/standalone/host.ts::openInClient` 调 `standaloneFrame.openApp`。Activity 和原生提醒沿用 `openActivity/openAlert`。区分 `openPreferred` 捕获的错误，目标无法解析时可退到卡片，用户取消后应停止。APP 内不要加载 Jump 再唤起自己。
- [ ] **外部唤起**。U2 沿用 `App/src-tauri/src/deeplink.rs` 的 `PendingLinks/deeplink_ready` 和 `App/src/features/content/openUrl.ts::readLink`。普通桌面主机进入 `openService.ts` 的 `openLink → open → openEntry → resolveOpenApp`，`sys.` 主机走 `registered` 分支，按 U3 打开。两条路径都要核对最终对象。
- [ ] **外发入口**。浏览器优先唤起时按 §3.1 生成 U1b。核对 `frame/msg_center/src/notify.rs::notify_text` 和新 M1 的 Tunnel 文本出口。只在已知目标主机且该 Zone 支持 Jump 时外发 U1b，保留直达 HTTPS 的方式。Rust 输出与 SDK 共用样例校验，不改历史 `row.url` 和消息快照。
- [ ] **到达与清理**。按 §3.2 区分目标成功、只打开窗口和业务失败回退。能回报到达时，宿主核验发起请求、窗口来源、目标对象和接收人，重读后再确认。`notify_clear_recent` 只清本机最近提醒，若作为产品的“清理”入口，须逐条调用相应服务端操作并保留失败项。批量清理跳过待答的 `input`。
- [ ] **定位单条提问**。`App/src-tauri/src/notify/model.rs` 的 `MessageRef.record_id` 只用于本机判断已读，序列化时跳过。`App/src/features/notify/types.ts` 的消息目标、`openService.ts::openAlert` 和 `Desktop/shared/activity/model.ts::messageSessionPath` 目前只定位会话。为单条 M1 在 Rust、TS 和路由间透传或按问题关联查回接收人侧 `msg_id`，以 `messageId` 打开原消息。会话汇总仍可只打开会话，不把最新一条消息当成原问题。
- [ ] **验证刷新**。同时打开 Web 和 APP，记录同一 ID 的 `get/list/summary`、卡片、Activity、托盘 recent 与原生提醒。断开一端，在另一端依次已读和清理，重连后旧页及未读都要收敛。原生平台不支持撤回时注明局限。Web 页内提示若尚无入口，复用上述增量数据，宿主已承担系统弹窗时不重复弹。

### 6.2 T1 先跑通，T2 按业务开放

**首条链路（建议）**　从 Task Center 新建下载，或通过 `file.saveas` 进入系统“另存为”页面。`Desktop/sysdlg/SaveAs.tsx` 在用户确认后才调用 `download.create`。两条路径创建的普通下载都进入 control-panel 的 `download/v1`。点失败通知应打开已有任务，不能重放保存意图或再次下载。用户取消确认或参数被拒且未建任务时没有 T1。

例如 §5.1 的 `source.link` 是 `/taskcenter?taskid=t-42`。点击时核对任务归属，用 `{ app: 'task-center', path: '/?taskid=t-42' }` 打开。若要从外部优先唤起客户端，按 §3.1 生成 `https://jump.alice.example/go/app.open#v=1&app=task-center&path=%2F%3Ftaskid%3Dt-42`。

**现有提醒**　`kernel/buckyos-api/src/task_mgr.rs` 的 `download/v1` 是 schema ID，通知版 **schema_version 为 2**，`presentation_schema.system_notify=progress`。`Desktop/shared/activity/tasks.ts` 拉取进度和终态，`App/src-tauri/src/notify/core.rs::task_alerts` 与 `model.rs::finished_tasks` 会为标记 `progress/completion` 的任务生成本地成功或失败提醒。这条路径本身没有 `notify_id`。

- [ ] 在 `frame/control_panel/src/download_mgr.rs` 跟踪 `handle_download_create → create_notify_download_task → run_download_task`。普通下载的 `download_failed` 和 `recover_interrupted_downloads` 的 `download_interrupted` 共用一次终态处理。只在 TaskMgr 确认 `Terminal + Failed` 后按 §5.1 发给 `creator.user_id`。请求超时先重读任务，未成功提交、取消、仍将重试都不发。`model_apps.rs::create_download_task` 也用同一 schema，含 `install_task_id` 的权重子任务交给安装流程归并。
- [ ] **明确哪个入口负责最终提醒**。建议给试点任务单独声明可识别的终态通知策略，若改已发布 schema 用新 revision，同步注册与旧任务读取。Web 和 APP 在运行中继续展示进度，终态只由服务端 `notice` 提醒。切换以任务创建时的策略为准，不能等通知到达才删已经弹过的本地提醒。未迁移任务按旧路径展示。处理好新旧客户端共存并记录尚会重复的版本组合。
- [ ] **补偿**。用原业务终态和稳定 key 恢复“失败已提交、发通知前进程退出”。重启能找回待发事件，同 key 续发。投递失败不改写任务结果，重发不重跑下载。只扫未结束任务的现有恢复逻辑不覆盖这一窗口。限制补偿起点，升级不重播历史终态。
- [ ] **T2**。普通文件下载成功默认不弹，成果在任务中心可查。重要成功须逐类列出业务条件、接收人、结果引用和复现步骤。可先以用户明确等待的大文件下载作为联调样例，验证 `Succeeded`、成果可访问和 `unread_only` 行为。未确认资格条件前不把全部 `Succeeded` 纳入。失败和成功基于同一次执行互斥，用户新建重试任务独立计算。

### 6.3 M1 把问题送进普通 IM，保留一次作答

**现有调用链**

1. `tools/buckyos-agent/commands/ask_user.ts → lib/ask.ts`。`askCall` 读取 `XLLM_RUN_ID/XLLM_CALL_ID` 和可选 `OPENDAN_SESSION_ID`。`askNotifyRequest` 组装 `input + timely`，键为 `ask:<run_id>:<call_id>`，默认 3 小时过期。`source` 有 `call_id`、可选 `session_id` 和 `link`。`--link` 接受站内路径或 HTTP(S)，与 `--browser` 互斥，后者用 `OPENDAN_AGENT_DID` 生成 `/?agent_browser=…&mode=page`。`askUser` 经 WebSDK 直连 msg-center，不经 Rust 的 `complete_notify_source`。等待时 `askResult` 返回 `pending_reason=user_input`、`task_id` 和取自 `view.url` 的地址。
2. `frame/msg_center/src/notify.rs` 的 `continue_send` 创建任务并授权、规划会话副本、写 `home`，再用 `send_copy` 投递，成功后写 `write_observation`。`plan_copies` 对 `timely` 取匹配的 `source.conversation` 和默认会话，按会话去重。直连的 `ask_user` 没有传 `conversation`，单靠 `source.session_id` 选不中来源会话。`default_session.rs::default_conversation` 可选中 Tunnel，路由不可用才回退 native。`home` 初始已读也无法关闭一个仍在等待的 `input`。
3. `frame/lib_opendan/src/bridge/msg.rs` 收 `buckyos.notify.delivered`，由 `notify.rs::notify_event` 写入会话背景。`frame/opendan/src/notify.rs::watch_answers` 通过列表、TaskMgr 事件和复查唤醒等待者。`frame/agent_tool/src/tasks_zone.rs` 读任务结果。`frame/lib_opendan/src/runner/goal.rs::questions_to_user` 还有独立的 Goal 提问路径，`question_key` 由 Goal ID 与问题文本摘要生成。

**建议改法**

- [ ] 单独标识 Agent 的新提问。保留一份内部 `input` 关联、任务、授权和过期处理，投递设为 `conversation_only`。不写 `sysnotify:*` 的 `home`，不生成 `MsgObjKind::Notify` 会话副本。改由已验证 Agent 身份向一条 native 会话发普通 `Chat`，优先发起问题的可用私聊，找不到则取本地默认会话。若默认或来源是已配置的外部 Tunnel，按 IM 路由另投该端，仍须保证站内可答。不要把私密问题自动广播到所有会话或群。
- [ ] 固定提问与投递关联。记录 `notify_id ↔ task_id ↔ Agent 会话/turn/call_id ↔ 用户侧 sessionId/messageId`。按问题与目标会话设幂等键。`Conversation.session_id` 属于 Agent 收件箱，不能直接充当用户侧会话 ID。native 正文包含可读问题、选项和可恢复定位信息。拿到用户侧锚点后按 §3.1 生成指向同一问题的 Tunnel 链接。兼顾 `askResult` 返回的 `url`，让 `MessageHubLink` 在没有 `home` 时也能查回原问题。投递失败可恢复，禁止静默留下无入口的等待任务。
- [ ] 把“回答问题”和“查看相关页面”分开。保留 `--link/--browser` 指向的辅助页面，用户返回时仍能回答原问题。卡片已有 `openAgentBrowserLink`，`Desktop/app/agent-browser/home/services.ts` 的 `agentBrowserNotifies` 还按 `/?agent_browser=` 前缀筛选。只在解析目标时转成 `agent-browser` 的 `app/path`，保留存量链接和浏览器接管、归还流程。
- [ ] 过滤需覆盖服务端列表、摘要、Web、Activity、APP 轮询，不能只藏卡片。建议普通 `notify.list` 在分页前排除新 IM 问题，`notify.summary` 使用相同范围。增设经授权的查询选项供等待者读取，`notify.get` 仍按权限可取。`frame/lib_opendan/src/notify.rs` 的 `ZoneNotify.list` 当前只返回 `items`，需保留游标或在封装内按需翻页。同步修改 `watch_answers`、`lib_opendan/src/runner/reports.rs::questions_of`、`opendan/src/browser/sessions.rs`、`Desktop/app/agent-browser/home/services.ts`、CLI 和相关 Goal 查询，验证分页与重启后仍能发现未答和已关闭的问题。
- [ ] 复用 `Desktop/shared/messagehub/msgobj.ts` 的 `messageAgentAsk/agent_ask.answer` 和 `components/conversation/history/AgentQuestions.tsx` 做选项、自由文本与历史展示。现有 `messageNotify` 只识别 `kind=notify`，发送一条聊天回复本身并不会提交 TaskMgr。首轮让明确的选项/文本提交复用 `answerNotify`，校验问题归属和选项，CAS 只允许一次成功。聊天或 Tunnel 代答保留 `runner/assembler.rs` 的 `UI_NOTIFY_RULE` 与 `agent-session notify show/answer` 关联，歧义时先确认问题，不把普通聊天自动当答案。
- [ ] 已读与已答分离。已答、忽略、过期、停止或撤销后所有端关闭作答控件，迟答展示已有结果。保留投递/关闭背景事件供 Agent 识别问题，不重复开启 Turn。并发作答、同 call 重放、进程重启、重复同文新问题都要测。核对 Goal 相同文本是原问题重试还是新实例。Agent Browser 的接管归还、旧版 `input`、普通应用审批和 `owner_host.rs` 的 `ask` 明确回归，不做全量替换。

### 6.4 A1/A2 接入任务故障，A3 复用 AICC 通知

**A3 已有发送方**　`frame/aicc/src/health.rs` 按 Provider 实例记录 `BalanceExhausted`，该实例下次调用成功或执行 `clear_provider` 后可进入下一周期。`frame/aicc/src/service/balance_notice.rs` 的 `BalanceNotices::observe` 安排向 Zone owner 发送 `todo / timely / notice`，重试沿用 `aicc:provider-balance-exhausted:<实例名>:<since_ms>`。能从 `ui_hints.balance_url` 解析出 HTTP(S) 地址时附服务商余额页。周期状态在内存中，不能据此承诺跨进程重启去重。

OpenDAN 收到 `provider_balance_exhausted` 时立即结束该次失败调用，`ui.rs` 有私聊提示，群里只给通用失败信息。保留这条分支，不按用户额度不足、服务不可达或通用任务失败再发一条。下面只列 A1/A2 待接入的条件。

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
- [ ] `link` 复用 `server/src/pages.rs::page_url`，已有 Surface 的 `id` 及 `block/record/occ`。建议追加 `annotation` 参数，同时修改 `Desktop/app/aiworkspace/links.ts::targetQuery/targetOf`、`standalone/StandalonePage.tsx` 和评论面板 `ui/shell/AnnotationsPanel.tsx`。APP 内沿用 `App/src/features/apps/catalog.ts::appOfUrl` 对 `aiws-` 独立主机的识别。不要把该主机当成 `app.open` 的 Zone，或把路径直接接到 `/workspace`。外发时若只能定位到通知卡片，保留卡片上的原链接，单列评论直达待验。页面加载或复用窗口后展开评论并高亮。无公开基址、评论已删或撤权时说明未定位，不能自动确认。

### 6.6 接入台账与扩展顺序

本表是静态核对结果，§6.1–6.5 给出主路径的具体函数。每次接入记录实际事件名、发送主体、key、接收人、目标、策略、测试名和结果。同一服务多种事件分行维护。

| 来源 | 事件及当前证据 | 状态与后续核对 |
| --- | --- | --- |
| 通知导航 | `SDK/src/invoke.ts`、`frame/jump/jump-core.js`、APP `readLink`、Desktop `StandaloneAppRoute` | 已有 U1b、U2 和 U3。待统一各通知入口的目标选择、外发和到达确认 |
| Ask User / Goal | M1　`ask.ts` 的 `ask:<run_id>:<call_id>` 和 `runner/goal.rs` 的 `goal:<id>:q:<摘要>` | 已有答题任务和可选业务链接，待切普通 IM。保留 Agent Browser 等等待者 |
| OpenDAN | A1/A2　`runner/outcome.rs`、`opendan/src/tasks.rs`、`ui.rs` | 已有失败分类、任务和回复，待补系统单发及会话状态行 |
| AICC | A3　`frame/aicc/src/service/balance_notice.rs` | 已发给 Zone owner，按实例和故障周期去重。回归卡片、外部余额页及与 A1/A2 的区分 |
| control-panel | T1　Task Center 或系统“另存为”创建的普通 `download/v1` 失败和重启中断 | 已有任务投影，按 §6.2 试点 |
| control-panel | T2　用户等待的重要下载成果 | 资格待定，未列入前普通成功不弹 |
| msg-center | S1/S2　`friend_service.rs` 收申请与关系确认 | 已有关系协议和申请卡片，待接去重、跳转 |
| Home Station | H1/H2　`ingress.rs` 的关注状态变化 | 有接收路径，撤回可靠性待双端验证 |
| Home Station | H3　`ingress.rs` 评论，`mentions.rs` 已发 `mention:<obj_id>` | 待扩展非提及评论与合并规则 |
| AI Workspace | W1/W2　`notices.rs` 评论 | 已有聚合通知，待补参与范围、单条定位与策略 |
| Home Station | T1　`drafts.rs::publish_due_drafts` 的 `draft-failed:<id>:<scheduled_at>` | 已发，补接收人隔离、草稿定位及失败补偿 |
| OpenDAN | T1　`frame/lib_opendan/src/sync.rs::tell_owner` 的 `sync:<task_id>:<run_id>` | 已有认证失败、连续失败提示，保留抑制条件，定位数据源 |
| OpenDAN | `frame/opendan/src/loader.rs::mark_runtime_sessions/tell_interrupted` | 已有运行环境异常和重启中断。与 A2 区分，定位受影响的会话 |
| Goal | `frame/lib_opendan/src/host/goals.rs::send_notify/session_ended/tell_failing` | 检查脚本产物、Goal 停止和连续失败分开对待。已有 A1/A2/A3 时不重复报同一故障 |
| AI Workspace | `server/src/notices.rs::reminder_notice` | 已有待办、日历提醒，保留到期与 `occ` 定位，评论改造做回归 |
| control-panel | `frame/control_panel/src/exclusive_invite.rs` 的 `exclusive-invite-resend` | 已发给签发人，补申请对应的邀请管理页，禁止在通知中带登录链接 |
| node-daemon | `kernel/node_daemon/src/domain/runtime.rs::notify_owner` | 已有域名凭据与证书异常，保留故障周期去重，补对应设置入口 |
| Agent 工具 | `frame/agent-did-object-lib/src/owner_host.rs`、`frame/lib_opendan/src/xagent_cli.rs` | `owner` 动作与显式 `notify send` 另有调用方。保留授权、幂等和旧链接，不能按 Agent 身份全部切换为 M1 |
| 其余模块 | 从 `src/bucky_project.yaml`、`src/Cargo.toml` 和应用注册清单继续核对 workflow、NFS、local-models、repo-service 等 | 尚未逐项验完。查业务终态、任务 schema、脚本及直接发送点。只需日志或前台临时提示的写“无需系统通知”和理由 |

#### 6.6.1 本轮实现与验证（2026-12-11）

上表保留接入前的核对结果。下表的“已验证”限于本地自动化覆盖到的部分，所有新增来源均待部署联调。除 M1 外已接入的新事件均为 `notice`、`center_only`、`keep`。`user` 指本次接收人，`query` 由 `notify_query` 按列出的字段顺序编码。

| 来源与事件 | 实际调用点、接收人及幂等键 | 展示与已验证的用例 |
| --- | --- | --- |
| control-panel · `task.failed` | `download_mgr.rs::run_download_task/recover_interrupted_downloads → report_download_failure`，普通下载创建者，`download:failed:<id>:<user>` | timely，按 taskid 到任务中心。`failed_download_requires_the_terminal_task_and_replays_without_im` 覆盖终态、伪造、回放及清理 |
| 申请通知权限的普通 App · `task.failed` | `msg_center/src/notify.rs::validate_event` 核对本应用、本人和失败任务，`task:failed:<id>:<user>` | timely，只接受本应用 `/app/<app>?taskid=…`。同上用例覆盖应用身份与目标 |
| T2 · `task.succeeded` | 仅预留 `unread_only` 映射。普通成功无需通知，重要任务名单待定 | 未启用发送。`download/v1` revision 3 以 `terminal_notify=server` 接管终态，旧版和模型安装子任务保留旧路径 |
| 绑定 Agent · `agent.question` | `ask.ts::askUser` 给 owner，`ask:<run_id>:<call_id>` | IM、`conversation_only`、`hidden`。`agent_question_is_one_answerable_chat_outside_the_center`、`notifications_follow_the_default_session` 验证站内题目、路由及未读 |
| Goal · `agent.question` | `runner/goal.rs::question_key` 给 owner，`goal:<id>:q:<epoch>:<activation>:<摘要前16位>` | 同 M1。`goal_session` 覆盖问题生命周期，`ZoneNotify.list` 分页查询，旧卡片按原任务处理 |
| OpenDAN · `ai.credit` / `ai.quota` | `opendan/src/tasks.rs::fail → turn_notice`，根 Turn 创建者，`turn:<query(agent,session,turn,user)>` | timely，卡片到余额或用量。`a_credit_refusal_tells_the_owner_to_recharge`、`a_quota_refusal_tells_the_owner_where_to_look` |
| OpenDAN · `ai.unavailable` | 同一 Turn 键。`runner/outcome.rs` 标记不可达且重试耗尽，`ui.rs::MsgCenterSink::compose` 写私聊状态行 | timely，卡片到 Provider 设置。`only_definitive_interruptions_are_reported`、`retries_used_up_fail_the_session_as_provider_unavailable` 检查分类、重试脱敏与历史 |
| AICC · `ai.provider_balance` | `service/balance_notice.rs::balance_notice` 给 Zone owner，沿用 `aicc:provider-balance-exhausted:<实例>:<since_ms>` | todo、timely，卡片可选余额页。`balance` 与 `a_provider_without_balance_tells_the_owner_to_top_it_up_at_once` 通过，实例故障周期仍在内存中 |
| msg-center · `friend.request` | `friend_service.rs::friend_notice` 给被申请人，`query(event,user,peer,request)` | timely，定位收件侧申请消息。`a_friend_request_and_its_acceptance_each_notify_only_the_recipient` |
| msg-center · `friend.added` | 同一函数给原申请人，键中的 event 改为确认事件 | quiet，定位关系资料。同上用例及 `friend_request_and_chat_cross_two_zones`，后者使用本机测试服务 |
| Home Station · `home.follow` | `ingress.rs::notify_follow` 给被关注的本地用户，`<event>:<entry>:<seq>:<user>` | quiet，关系资料。`friend_derived_follows` |
| Home Station · `home.unfollow` | 同一函数，仅已观察到的有效撤回，按事件和序列分开 | quiet，关系资料。`sources` 通过，远端撤回传播待验 |
| Home Station · `home.comment` | `ingress.rs → lib.rs::notify_event` 给内容作者，`comment:<规范化对象ID>:<user>` | timely，按 entry 和 comment 定位。`comments_likes_views_and_stats`，合并作者提及 |
| Home Station · `home.draft.failed` | `drafts.rs::publish_due_drafts` 给草稿用户，`draft-failed:<id>:<scheduled_at>:<user>` | timely，草稿。`drafts_and_scheduled_publishing`。发送失败最多尝试三次，进程退出后的补发仍待完善 |
| Workspace · `aiws.comment.direct` | `server/src/notices.rs::comment_notice` 给仍可读的本地作者或被提及者，`aiws:comments:<ws_id>:<annotation_id>:<user>` | timely，保留独立主机和 annotation。`a_comment_on_a_record_concerns_who_wrote_it` |
| Workspace · `aiws.comment.participant` | 同上键，`store/src/notices.rs` 从较早提交的评论恢复参与资格，逐人核权。与直接命中取高 | quiet，逐条定位。`a_comment_tells_whom_it_concerns_and_nobody_else`。待办、日历仍按原规则，`reminders_come_when_they_are_due` 通过 |

**导航与跨端**　`Desktop/shared/activity/notifies.ts::notificationTarget` 统一 Web 和 APP 的目标选择，业务直达缺少关联回执时保留显式已读。`NotifyCard` 只在指向该详情、当前页可见且卡片实际到达时确认普通通知。`notify_text` 在 `BUCKYOS_NOTIFY_JUMP_HOST` 与已部署的桌面主机匹配时提供绑定 Zone 的 Jump，未配置时保留网页入口。`jump_preserves_recipient_anchors_and_desktop_hosts` 与 SDK 共享样例覆盖普通及 `sys.` 主机。独立 Workspace 缺少可验证主机或对象时回卡片。`exclusive_invite.rs` 保留签发人和原键，增加邀请管理页定位。`domain/runtime.rs::notify_owner` 保留故障周期和 owner，补 Zone 设置入口。

**已核对源码**　`sync.rs::tell_owner` 的任务没有可验证的数据源页面参数，`loader.rs::tell_interrupted` 聚合多个会话，仍保留原提示。`host/goals.rs::tell_failing` 跳过已分类的重复故障。`owner_host.rs` 和显式 `notify send` 保留原授权与卡片。workflow、NFS、local-models、repo-service 未查到直接调用 `notify.send` 的入口，尚未逐一验完业务脚本及终态，无新增发送方。

**本地回归**　以 §7.2 的包和过滤器为准。Rust 使用 `cargo test --offline`，部分测试在 `--no-run` 编译后执行生成的测试程序并传 `--test-threads=1`。前端使用各仓库 `node_modules/.bin` 和本地 SDK。

- `buckyos-api msg_notify` 6，`msg_center test_notify test_contact_network` 43，`control_panel download_mgr exclusive_invite` 16，`task_manager` 44，`aicc balance` 7，`node_daemon domain::` 60 项通过。打包环境下的 owner 扩展和外网 DNS 冒烟各跳过 1 项。
- `libopendan` 的 `notify/retry/turn_task/goal_session` 分别通过 5、7、13、63 项，`opendan loader` 38 项通过，跳过人工检查 1 项。`homestation compose/sources/interactions` 分别通过 8、4、3 项，`aiworkspace notices` 5 项通过。
- `node frame/jump/jump-core.test.js` 2，`deno test -A lib/ask_test.ts` 10，SDK `tsc -p tsconfig.build.json` 和 Jest 168，Desktop `tsc -b`、Deno 27、Playwright 模拟服务 43，APP `tsc --noEmit`、Vitest 62、Tauri `--lib -- notify deeplink` 25 项通过。
- `messagehub-notify.spec.ts` 新增私聊答题与定向已读用例，`messagehub-notify.test.ts` 覆盖断线重读相同内容恢复可用状态。原生 `paging_past_seen_capacity_never_realerts`、`read_elsewhere_means_gone_here`、`a_delayed_read_for_an_old_message_keeps_its_newer_replacement` 通过。
- 同步 `ask_user`、Jarvis 的 `analyze_intent/work_simple/plan_simple/goal`、`ui_core/owner/browser/goal_delivery` 手册源文件。用 `tomllib` 解析了全部 8 份 behavior TOML。`python3 src/tools/doc_translations.py check` 显示 SDK 英文和法文 `app-notify.md` 待按翻译工作流生成。
- 初跑遇到回环端口受限、Linux 原生库缺失和旧断言失败。改用本机回环测试和已有 sysroot，修复中断重试原文泄露，更新忽略问题确认及本地化断言后复测。`uv run --offline --no-sync src/check.py` 显示 Zone 已激活、Running With Warnings，端口可达。未替换正在运行的服务。
- **待联调**　实际下载及重启补偿、LLM 断联后父会话与压缩历史、真实 Tunnel、同账号多端离线恢复、旧库升级回退、外部访客与撤权、Workspace 复用窗口定位、服务提交后进程立即退出的补发。Linux 只跑原生逻辑测试，Linux/macOS/Windows 的系统展示和撤回、Android 后台服务、iOS 应用内同步均未实机验证。iOS 系统弹窗仍为占位实现。
- **发布顺序**　先部署兼容读取的客户端与 msg-center，再切换各来源。旧客户端可能把 revision 3 的下载终态再弹一次，旧服务端可能按旧 input 投递。回退保留读取和答题能力，停止新来源，保留原状态和业务键，禁止重发历史。

## 7. 如何验收

### 7.1 场景与可检查结果

使用两个本地账号、同一账号的 Web 和 APP，另备可离线的移动端。先记角标基线。每次记录脱敏的 `Zone/用户、业务 key、notify_id、task_id、sessionId/messageId` 中实际存在的字段，并分别检查接口和 UI。没有该类记录时也要能证明数量为零。

| 用例 | 操作 | 通过标准 |
| --- | --- | --- |
| T1 闭环 | 分别从 Task Center 和系统“另存为”创建下载，制造失败，重复处理并重启。分别点 Web 铃铛、APP Activity 和原生提醒 | 每次执行、每个接收人只有一个 `notify_id`，`notify.open` 增 1，IM 未读不变。每端最多一次提示，精确到同一 `taskid`，不新增下载。确认到达或显式已读后恢复基线。清理后各端移除，任务仍可查 |
| T2 与普通任务 | 模拟已纳入的长任务成功、普通成功、取消、失败后新建重试 | 仅合资格的成功产生 `normal`，读后从 Activity 消失。普通成功、取消不弹，新执行有独立 key。进度不会因去重消失 |
| M1 可达 | 未配 Tunnel、默认 Telegram、Tunnel 不通各试一次。后台 Work 和 Goal 分别提问。在同一会话追加一条新消息，再点原提问的单条提醒 | 定位到原问题。站内一条可答问题，按路由投递外部渠道。初始站内未读按 IM 增加，中心增量为 0。读过未答、重启、再打开仍能回答 |
| M1 辅助页面 | 分别使用 `--link`、`--browser`，从问题进入业务页面再返回。另测旧版 `input` | 原问题仍可答。Agent 浏览器打开正确 Agent 的页面，操作页面不提交答案。旧卡片和接管归还流程可用 |
| M1 并发 | 两端同时选不同答案，同一 call 重放，分别测试自由文本、忽略、过期、停止 | 同一问题一个 HumanSet 任务，只有一次结果提交生效，另一端展示真实结果，原等待者正确继续或结束，其他问题不受影响 |
| A1/A2 | 注入 `credit_insufficient`、`quota_exhausted`、可达性重试耗尽。再跑一次瞬时失败后成功、无权使用模型、主动停止 | 前三项每次中断一条故障详情、一行相关会话灰字、零额外 IM 未读。后三项无误报。LLM 不可用时也可发送，普通用户和群无敏感详情 |
| A3 服务商余额 | 同一实例的多个模型连续报 `provider_balance_exhausted`，恢复一次成功调用后再次耗尽。分别有、无 `balance_url` | 同一进程内每个周期只给 Zone owner 一条余额通知，无 A1/A2/T1 重报。点击到卡片，站外余额页由用户另行打开。群聊不显示账户详情 |
| 恢复继续 | 故障后重启，修复后说“继续”，另开无关会话 | 实际送给模型的历史含简短中断原因和关联。先读当前任务状态。无关会话不注入，诊断按权限读取 |
| 状态与分页 | 造超过 200 条记录，含同毫秒、整页隐藏、旧页已读项。手机离线期间 Web 读后清理，再让旧请求迟到 | 旧页不复活，重新登录/切 Zone 无串号。已读和清理后不补弹。摘要分项与完整分页结果一致。`hidden` 不进 Activity，保留项仍可从中心查 |
| 指定 Zone 打开 | 用 §3.1 的通知、任务、具体消息分别测 U2 冷启动、热启动、U1b 唤起和“在浏览器中前往”。覆盖普通主机和 `sys.` 桌面 | 同一对象、相同参数。APP 内复用合适窗口，网页保留查询参数，无循环。断开公共 Jump 仍可用。未部署 Zone Jump 时有直达网页入口 |
| 跨 Zone 和异常链接 | 客户端当前为 Bob，点击 Alice 的通知。再测 Alice 未登记、账号已换、公共 `app.open`、U1b 夹带 `zone/choose`、重复字段、超长链接和非法路径 | 只打开匹配的 Alice 目标。未知 Zone 不代选、不自动添加。非法输入拒绝，账号不匹配不泄露内容、不写已读 |
| 到达与回退 | 模拟登录取消、无回执、只聚焦窗口、任务被删、撤权和已清理的旧提醒，再显式已读 | 到达前未读不变。业务直达失败退回卡片不误读，清理项不复活。显式已读仅影响原记录，其他端重读后收敛 |
| S1/S2 | 同 Zone、跨 Zone 申请，重投、交叉申请、接受、撤回、忽略 | 一份申请入口，原操作有效且不会因已读被接受。确认后仅一次关系变更，旧卡片显示终态 |
| H1–H3 | 关注、Head 乱序和重放、撤回、再关注。同一评论经推拉到达且 @ 作者 | 每次有效变化各一条，无法证明取关时无 H2。评论只提醒一次，点击展开原评论，清理不删内容 |
| W1/W2 | 邀请进入、只读、首次评论、跨页新评论、直接回复和 @ 同时命中、撤权、匿名同名、批次部分发送失败 | 只读无订阅，参与后只收有权限的后续评论，W1 优先。多接收人各自一份、互不影响。每条能定位，重试不吞新评论，撤权后不再发送 |
| 权限和兼容 | 未声明、禁用、越级、跨用户、伪造系统事件或目标。旧 `notice/input` 缺新字段 | 非法发送无副作用。旧卡片可查可答，开关仍有效。旧版本存量、升级中断与回放都能按 §5.3 验证 |

### 7.2 回归入口

**本次核对**　Jump 静态页的 Node 测试 2 项、WebSDK Jest 162 项、APP Vitest 56 项、Desktop 数据模型 Deno 23 项、`ask_user` Deno 10 项通过。另用 §3.1 的六种目标分别核对普通主机和 `sys.` 桌面的 SDK 转换、Jump 解析与客户端 `readLink`。Desktop 用 Playwright 和模拟服务抽测 6 项通过，另用 SDK 生成的 U3 路径验证通知卡片和任务详情都能定位。未跑 Rust 回归，未验证真实 Zone 投递、外部 Tunnel、真机唤起或跨端已读。

**后续回归**　按改动选择以下命令。用 [共享样例](../../buckyos-websdk/tests/invoke_vectors.json) 对照 SDK、静态页和客户端，补 §3.1 中通知、任务和消息的往返用例。保留原有双卡片和聚合通知的旧协议用例，另测新模式。

**在 `buckyos/src/` 执行**

```bash
cargo test -p buckyos-api msg_notify -- --test-threads=1
cargo test -p msg_center test_notify -- --test-threads=1
cargo test -p msg_center test_contact_network -- --test-threads=1
cargo test -p control_panel download_mgr -- --test-threads=1
cargo test -p aicc balance -- --test-threads=1
cargo test -p task_manager -- --test-threads=1
cargo test -p libopendan --test notify --test retry --test turn_task --test goal_session -- --test-threads=1
cargo test -p opendan --test loader -- --test-threads=1
cargo test -p homestation --test compose --test sources --test interactions -- --test-threads=1
cargo test -p aiworkspace --test notices -- --test-threads=1
node --test frame/jump/jump-core.test.js
(cd tools/buckyos-agent && deno test -A lib/ask_test.ts)
```

**前端与客户端**　先确认消费到本次 SDK 和共享源码。`tools/buckyos-agent/deno.json` 引用已构建的 SDK 分发包。Desktop 与 APP 的 `pnpm build` 会运行 `pnpm update --no-save buckyos`，不要把发布包的结果当成本地 SDK 联调证据。

```bash
# buckyos-websdk/
pnpm exec jest --runInBand tests/msg_center_client.test.ts tests/open_app.test.ts tests/invoke.test.ts tests/hybrid_sso/fixtures.test.ts

# buckyos/src/frame/desktop/
pnpm check
deno test -A --no-check --config tests/datamodel/messagehub.deno.json tests/datamodel/activity.test.ts tests/datamodel/messagehub-notify.test.ts
VITE_CP_USE_MOCK=true pnpm exec playwright test pages/invoke.spec.ts pages/messagehub-notify.spec.ts pages/messagehub-deeplink.spec.ts pages/open-app.spec.ts pages/task-center.spec.ts flows/mobile-tray.spec.ts

# BuckyOSApp/
pnpm exec vitest run src/features/activity/view.test.ts src/features/content/openUrl.test.ts src/features/content/openService.test.ts src/features/content/clientRuntime.test.ts
cargo test --manifest-path src-tauri/Cargo.toml --lib deeplink -- --test-threads=1
cargo test --manifest-path src-tauri/Cargo.toml --lib notify -- --test-threads=1
```

优先在 `frame/msg_center/src/test_notify.rs` 扩展 `levels_decide_copies_and_where_unread_lands`、`the_summary_counts_open_notifications_and_unread_messages`、`an_interrupted_send_resumes_with_the_same_key` 相邻场景。`frame/opendan/tests/loader.rs` 已有额度拒绝、子会话失败和问题关闭测试。`frame/aiworkspace/server/tests/notices.rs` 已有作者、记录、权限与聚合测试。核对测试过滤命中数量，零用例不算通过。

### 7.3 每批交付

- 在 §6.6 回填实际协议、源文件与函数、测试名和证据。列出已运行命令、失败与未测项。按“已核对源码 / 已实现待联调 / 已验证 / 无需通知”更新，逐平台注明。
- 真实 Zone 联调前在 `buckyos/` 执行 `uv run src/check.py`，确认已激活且相关服务可用。单测、mock UI、真实 Zone、外部 Tunnel 和各宿主系统分别记录。特别注意 `App/src-tauri/src/notify/alerts/ios.rs` 目前 `show` 直接返回成功且未实现权限请求，iOS 应用内同步和系统弹窗必须分开验收。Android 要覆盖后台服务，桌面区分 macOS、Windows 和 Linux。
- 涉及公开协议时同步设计、SDK 中文稿和消费端，译文按仓库流程生成。M1/A1/A2 同步检查 `tools/buckyos-agent/readme.md`、`apps/jarvis_agent/agent/` 下相关 behaviors、`cmd_skills/ui_core`、`cmd_skills/owner`、`cmd_skills/browser` 与 `goal_skills/goal_delivery`。修改生成源，勿只改 `dist/rootfs` 副本。
- 灰度先升级读取和展示，再启用新来源。回退时停止新事件切换，保留已有问题及新旧记录的读取和回答能力。不能重置已读、清空库或靠重发历史来修复。

## 8. 仍需产品决定的事项

| 待定项 | 决定前的联调默认值 |
| --- | --- |
| 网页已关闭且无外部 Tunnel 的关键提问 | 保证站内未读、可找回、可作答。暂不承诺离线推送 |
| 主 Agent 主动感知的系统组件范围 | 只自动记录当前任务链的中断，其他故障按授权主动诊断 |
| 哪些外部业务页值得接入到达确认 | 路径按 §3 固定。缺少可信回执或原通知关联时，保留显式“已读”。不向 `app.open` 添加回调参数 |
| 权限细分、等级上限、保留期、重要长任务名单 | 先用 §4.2 和 §5.2 的建议，不自行增设删除期限或通用时长阈值 |
| 参与后关注范围、退订和外部访客 | 本地可识别账号按 Workspace 可见范围试验，撤权即停。外部身份无可信映射不投递 |
| 尚无原生提醒能力的平台 | 先保证 APP 内状态和导航，系统权限、展示及撤回单列交付状态 |

决定变化时同步更新事件表、发送规则、台账和验收用例。
