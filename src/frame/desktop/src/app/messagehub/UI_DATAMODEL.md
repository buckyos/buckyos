# MessageHub UI DataModel

- 文档版本：v0.20（2026-11-23：Agent 的默认会话、渠道会话只读列出、`/new`、会话的记忆模式，见 §3.3.3 / §3.3.7 / §4.1.2 / §9.2）；v0.19（2026-11-11：Turn 的停止 / 停止并撤回 / 恢复只放在输入框上方那一行，占位消息的任务区和工作卡片区不再带这组按钮，见 §3.5.9）；v0.18（2026-11-10：自己名下 Agent 会话的 Agent 面板（Info 按钮 / 标题 / 触屏左滑）、前台消息状态与占位消息上的停止 / 停止并撤回 / 恢复、子会话树与节点控制、「开始新对话」与时间线分隔、提示词版本、近期产物、实体级免打扰对新会话的继承，见 §3.5.9 / §4.4 / §5.3.2 / §9.1 / §9.2）；v0.17（2026-11-09：群聊发送者头像与资料入口、会话头的搜索与 ⋮ 菜单（编辑信息 / 静音 / 清空聊天记录）、列表「发起聊天」与会话列表「新建会话」分开、`ui.description`、`msg.clear_session`，见 §3.5.8 / §4.1.2 / §4.4 / §4.5 / §5.3.1 / §9.2）；v0.16（2026-10-19：Telegram 式语音消息（`MsgObject.voice`）、Composer 表情面板与纯 emoji 大字显示，见 §3.5.1 / §3.5.2 / §3.5.7 / §4.2）；v0.15（2026-10-17：My Network 升级 M6 — 选人、入群、加好友、关系操作改用 `components/network/` 公共组件；`access_level` 的 `friend` 改名 `allow`；未知 DID 作为待建会话的实体打开（`addPeer`）；好友请求卡片，见 §3.7 / §4.6）；v0.14（2026-10-12：实体列表标题栏改为 编辑 / 身份与未读总数（同步状态） / + / ⋮，编辑模式批量置顶与静音，store `syncStatus`，见 §4.1.1）；v0.13（2026-10-12：提交即出待发气泡与上传进度、附件下载按钮、iPhone 照片去重与 HEIC 转 JPEG，见 §4.2 / §3.5.1）；v0.12（2026-10-11：System Notify — “系统通知”实体与三个分类会话、通知卡片、`?notify=` 深链，见 §3.5.6）；v0.11（2026-10-04：Agent 回复的 `agent_task`、edit 整体替换内容、任务区 / 任务树 / 通用消息详情、消息级深链，见 §3.5.4）；v0.10（2026-10-01：Session 参与者列表与移出入口、@ 自动补全，见 §3.7）；v0.9（2026-10-01：buckyos#638 — 分栏拖动、任意会话的消息回应与取消、实体列表隐藏 root 与本人，见 §3.7 / §4.1 / §5）；v0.8（2026-10-01：取消成员 proof、群管理与消息关系 UI，见 §3.7）；v0.7（2026-10-01：接入 Self-host Group v2 — 建群、成员、邀请、群会话发送，见 §3.7）；v0.6（2026-09-07：真实接入 — 会话登记 / 生命周期 / 授权 / 对象访问落地，§9.4 记录执行结果）
- 文档类型：UI DataModel 设计文档（WebUI Dev Loop 阶段三产物）
- 模块位置：`src/frame/desktop/src/app/messagehub`
- 上游文档：
  - PRD：`product/message_hub/MessageHub_Web_UI_PRD.md` v0.3
  - 状态与日志：`design/message_hub/Session State and Action Log.md` v0.1（目标契约，待实现）
  - 原型现状盘点：`product/message_hub/MessageHub_Current_UI_Model_Data.md` v0.3
  - 后端数据模型：`src/kernel/buckyos-api/src/msg_center_client.rs`、`src/frame/msg_center/src/`
- 下游用途：`integrate-ui-datamodel-with-backend`

---

## 1. Overview

### 1.1 本文档解决的问题

MessageHub 原型已经收敛（Entity List / Conversation View / Details 三层结构 + 多 Session 切换 + 消息投影 + Composer 草稿），
原型通过 `mock/store.ts` 统一管理 `mock/data.ts` seed、持久差量与历史 reader；其模型与 `msg-center` 的真实数据模型之间存在三处结构性错位：

1. **后端 Session API 没有统一的 Entity 聚合模型。** `msg-center` 的会话读取面只有 `SessionSummary`（会话摘要）与 `SessionMessageItem`（会话时间线），
   两者都在 owner 范围内以 `session_id` 为键。UI 的「实体 → 会话」两级结构必须由投影得到。
2. **当前 Session API 没有共享标题、置顶、静音等完整模型。** 个人展示属性走 `ui_session.*`；
   共享标题与成员会话昵称属于新增的持久业务状态，不能用个人显示标题或无约束 KV 代替（§3.3.5）。
3. **消息活动时间与属性更新时间必须分开。** mock 已将摘要、历史追加和活动排序统一到 store；
   接后端时仍不能将 `SessionSummary.updated_at_ms` 直接映射为消息活动时间。状态与 Action Log 不推进活动时间。

本文档定义的就是这三层之间的稳定边界：**协议层 → UI DataModel 层 → 组件层**。

2026-09-07 源码 Review 补充：上述结构可以保留，但集成还必须对齐邮箱记录与回执、
提交结果与逐目标投递、请求箱、对象附件及 Session 生命周期。本文分别标明原型现状、现有 RPC
和待实现契约；本次只修改文档，验收条件见 §9.4，不表示 mock 或后端已经补齐。

### 1.2 分层约定

```text
协议层（Rust 镜像，禁止按 UI 需要改形）
  protocol/msgobj.ts        —— MessageObject（SDK `ndn.MsgObject` 加扩展字段）和读取函数
  datamodel/sessionApi.ts   —— SessionSummary / SessionMessageItem / MailboxRecord / 分页游标
        │
        │  projection（本文档第 3 章定义的映射规则）
        ▼
UI DataModel 层（本文档定义，UI 需求驱动）
  Entity / EntitySession / EntityDetail / ConversationListItem / ComposerDraft / MessageHubViewState
        │
        ▼
组件层
  EntityList / SessionSidebar / ConversationView / ConversationHistoryPane / EntityDetails / SessionDetails / ConversationComposer
```

约束：

- 协议镜像必须与真实后端一致；纯展示提示走 `ui_*` meta 或 `ui_session` KV。
  owner、稳定连接绑定、创建策略与授权能力属于业务契约，不能伪装为客户端 KV 权限开关。
  本次字段与交互已在 mock 中落地；真实能力仍须补齐后端契约再更新协议镜像，缺口见 §9.3。
- UI DataModel 层 **不得** 1:1 镜像 KRPC 结构。`SessionSummary` 与 `EntitySession` 不是同一个东西。
- 组件层 **不得** 直接调用 `datamodel/sessionApi.ts`，只消费 UI DataModel。

### 1.3 覆盖的视图

| 视图 | 组件 | 主数据 |
|------|------|--------|
| Panel A 实体列表 | `EntityList` | `Entity[]` + `EntityListQuery` |
| Panel A 下钻面板 | `EntityList` / `DrilldownPanel` | `Entity.children` + `Entity.childrenSections` |
| Session 侧栏 | `SessionSidebar` | `EntitySession[]` |
| Panel B 会话视图 | `ConversationView` / `ConversationHistoryPane` | `ConversationProjection` + `ConversationListItem[]` |
| Panel B 输入区 | `ConversationComposer` | `ComposerDraft` |
| Panel C 实体详情 | `EntityDetails` | `EntityDetail` + owner / entity 创建策略 |
| Panel C 会话详情 | `SessionDetails` | `Session` + `SessionAccess` + `SessionPreferences` |
| 创建 / 归档 / 删除 | `SessionDialogs` | Zod 输入模型 + WindowDialogProvider |
| 发起聊天 | `NewChatDialog` | `Entity[]` + `contact.lookup` 候选，见 §4.1.2 |
| 会话内搜索 | `components/conversation/search/ConversationSearchBar` | 已加载时间线的行 + `loadOlder`，见 §5.3.1 |
| 参与者资料 | 系统对话框 `sysdlg/entity_info`（桌面）/ `ProfileDetails`（触屏详情页） | `components/network/EntityInfo`，见 §3.5.8 |

### 1.4a 2026-09-06 已落地原型（本节时间口径优先）

2026-09-07 起组件通过 `store/` 的 `MessageHubStore` 接口取数据：mock 模式仍是 `mock/store.ts`，
真实模式是 `api/store.ts`（msg-center RPC）。本节描述的时间口径两种实现一致；真实模式的字段来源见
[当前 UI Model Data §8](../../../../../../product/message_hub/MessageHub_Current_UI_Model_Data.md)。

`mock/store.ts` 是 mock 原型的唯一可变业务数据源，组件通过 `useSyncExternalStore` 订阅。
本文后续 `EntitySession`、权威状态引用和 KRPC DTO 仍包含集成目标；当前实现精确字段见
[当前 UI Model Data](../../../../../../product/message_hub/MessageHub_Current_UI_Model_Data.md)。

| 范畴 | 当前实现 |
|---|---|
| 引用 | Session 以 JSON 编码 `(ownerDid, sessionId)` 寻址；reader、文本 / 文件草稿和 UI 偏好再加 viewerDid |
| 身份 | 默认 mock 登录用户；明确 `mode=observe` + ownerDid 才能观察允许的 Agent，拒绝时不回退用户缓存 |
| 连接 | native / tunnel / unknown 稳定 binding；tunnel 区分实例、端点和远端上下文；删除不移除连接 |
| 生命周期 | `active` / `archived`；删除保留时间水位与最小来源信息，移除本地历史引用、文本 / 文件草稿与偏好 |
| 持久化 | `messagehub-prototype-v1` IndexedDB 保存小型 Session 元数据和 mock 消息差量；长 seed 沿用现有 IndexedDB reader |
| 临时状态 | 带 member DID 与过期时间的运行态、绑定版本对应的写入确认均仅存在内存，刷新 / 切换 owner 清除 |
| 详情目标 | `detailsTarget: 'entity' | 'session' | 'message' | 'profile' | null`，会话详情跟随当前有效 Session；`profile` 只在触屏布局出现（§3.5.8）；移动详情覆盖 Conversation，保持其挂载；桌面端会话侧栏与详情仅在聊天区仍有 480px（`CONVERSATION_MIN_READING_WIDTH`）时并排，否则改为覆盖抽屉（先让详情成为抽屉） |
| 创建输入 | store 入参 `createSessionSchema`: entityId、trim 后最多 64 字符 title、可选 description（最多 500）、连接；对话框用 `newSessionFormSchema`（title 必填，见 §4.1.2）；当前只创建 chat |
| 编辑输入 | `sharedStateSchema`（title / description 64 / 500 字符）、`memberStateSchema`（nickname 64 字符）、`presentationSchema`（title / description / pinned / muted） |
| 操作状态 | 初始化 loading / error / retry；创建、编辑、管理和发送具有 pending / error，成功提交后才发布 store 结果 |
| 批量已读 | 自己的“更多”菜单提供“全部标为已读”，覆盖归档、静音及未加载会话；真实 store 分页收集未读记录后持久化为 READ，再刷新摘要，失败时提示重试；Agent 观察模式不可用 |
| Action 过滤 | `SessionPreferences.showActions` 默认 true；开关位于会话详情的“偏好设置”；只能在 projection 过滤，不删除原始消息，不改业务状态 |

`lastActiveAt` 的唯一语义是最后有效消息活动时间：

- 新建空会话使用创建时间，reader 长度为 0。
- 普通 chat / group_msg，以及有正文或 output 引用的 deliver 结果，按 `max(旧时间, 消息时间)` 推进。
- typing / processing / active / statusLine、共享 / 成员状态、个人标题、Action Log、已读与投递变化均不推进。
- 归档 / 恢复 / 删除、偏好开关和分钟 tick 不推进；只有新的有效普通消息可自动解除归档。
- 重放已处理的消息 ID 不重复算活动；删除水位之前的消息不能复活会话或历史。
- 列表时间、排序和 Entity 聚合都使用此字段。摘要自己的 timestamp 不能反推活动时间。
- 相对时间为 now / 刚刚、整数 m / h / d；未知为 `—`，未来时间按零时间差处理。完整本地时间置于 title。

Action 类别严格使用 `kind === 'event' && content.machine?.intent === 'buckyos.action_log'`。
渲染先验证 schema_version，再读取 action / actor / subject。未知动作或版本回落为摘要，不执行载荷。
projection 保留 raw `messageIndex` 与 `messageCount`，重新生成可见 entries、日期和 totalCount；
全过滤显示“当前消息已被过滤”。过滤偏好按 viewer / owner / session 持久化，观察者只能修改自己的此项偏好。

原型开发环境通过 `window.__messageHubMock` 提供延迟 / 失败、时钟、runtime、共享 / 成员状态、
普通消息、投递、连接发现与连接失效事件注入。该入口只在 Vite DEV 暴露，不进入产品操作界面。
这些动作不是 KRPC，不代表真实服务完成了归档、物理删除、代理授权或远端线程创建。

### 1.4 产品不变量与术语

1. 真实 Entity 均以 DID 标识，可作为 `MsgObject.from: DID` 或 `to: DID[]`。
   子实体有自己的 DID；父子关系不合并消息、Session 或权限。仅表示上下文的 topic 是 Session，
   只有可独立寻址的 topic 才是子实体。
2. 实体间每条持久消息都必须有会话归属；准确地说，每个 owner 的本地消息记录归入一个 Session。
   同一消息可在不同 owner 视角下有不同 `session_id`，Session 的引用键是 `(ownerDid, sessionId)`。
3. 同一 owner 与同一对端可以有多个 Session。每条到该实体的 tunnel 连接至少对应一个独立 Session；
   同一连接支持多 Session 时再细分远端 thread / topic。不同实例、不同端点不能因联系人合并或 topic 同名而串会话。
4. 隧道会话通常默认只读；满足发送能力与授权后，显式确认外部软件历史风险才能启用当前 Session 写入。
5. BuckyOS 原生连接默认允许各类实体手工创建 Session；外部连接仍受实体创建策略和平台能力限制。
   “允许手工创建到该实体的会话”是 `(ownerDid, entityId)` 级配置，与发送权限分开。
6. 默认 owner 是登录用户；从 Agent 主页观察其会话时，owner 是 Agent，实际 viewer 仍是登录用户。
   首期 Agent 视角全部只读，包括已读状态与配置；未来代 Agent 写入需要独立授权。

本文的 tunnel 指后端外部平台 MessageTunnel。产品中的“通信连接”也包括原生 DID 通信；
后端同名的 MessageHub native transport 不是外部 tunnel。原生连接建立后也自动产生默认 Session，
但不套用外部软件历史风险确认。详见 PRD §6.7–§6.8、§9。

---

## 2. 协议层参考（不属于 UI DataModel，但决定其边界）

只列出 UI 投影会读到的部分，完整定义见 `datamodel/sessionApi.ts` 与 `msg_center_client.rs`。

```ts
type MailboxKind = 'INBOX' | 'SENT' | 'GROUP_INBOX' | 'REQUEST_BOX'
type RecipientState = 'UNREAD' | 'READING' | 'READ' | 'ARCHIVED' | 'DELETED'
type SessionMessageDirection = 'in' | 'out'
type SessionDeliveryOverall = 'sending' | 'delivered' | 'partial_failed' | 'failed'

interface SessionSummary {
  session_id: string
  last_record?: MailboxRecordWithObject
  unread_count: number
  updated_at_ms: number
}

interface SessionMessageItem {
  record_id: string
  msg_id: string
  direction: SessionMessageDirection
  box_kind: MailboxKind
  sort_key: number
  from: DID
  to: DID
  recipient_state?: RecipientState   // 仅 inbound
  delivery?: SessionDeliveryView     // 仅 outbound
  msg?: MsgObject | null
}
```

### 2.1 `session_id` 的当前后端生成规则

`msg_center.rs::derive_session_id` 的优先级：

1. `msg.to_session`（MsgObject v2）
2. 群消息：`msg.to[0]`（即 group DID，群的默认会话）；群消息只按 `to_session` 路由，不使用第 3 条的线索
3. `msg.thread.correlation_id` / `meta.session_id` / `meta.owner_session_id` / 若干 payload 指针
4. 直接消息：`SENT` 箱用 `dm:{msg.to[0]}`，收件箱用 `dm:{msg.from}`

这是当前实现的推导规则，不是完整的目标会话身份契约。`to_session` 优先于其它上下文；`thread.topic`
只是语义 hint，不参与推导（带 `thread.topic` 但没有 `to_session` 的群消息被拒绝：`missing-to-session`）。
不同 tunnel 的同名会话可能碰撞；`MailboxRecord.session_id` 目前仍可为空。
目标要求后端保存稳定的 owner / 对端 / 连接 / 远端上下文绑定（§3.3.2），不得依赖标题或最近一条消息决定路由。
在绑定接口补齐前，§3.2.1 只作展示归类，不能据此确认空会话身份、开启写入或合并 Session。

### 2.2 后端未提供、必须由 UI 侧存储的属性

`MailboxRecord` 与 `SessionSummary` 都没有以下字段，UI 需要的它们只能落在 `ui_session.update_state` /
`ui_session.get_state` / `ui_session.list_state`（`UiSessionStateEntry { session_id, key, value, updated_at_ms }`）：

- 会话个人显示标题（仅当前用户的展示覆盖，不是共享标题）
- 会话置顶 / 静音
- 会话本地标签
- 未发送草稿
- 客户端已读水位

第 4.4 节给出这组 KV 的保留 key 约定。

---

## 3. UI DataModel 定义

### 3.1 标识与基础类型

```ts
/** 规范化后的实体 DID。UI 内所有实体引用都用它，不再使用 mock 风格的短 id。 */
export type EntityId = DID

/** msg-center 的会话投影键，对 UI 不透明，禁止解析后用于业务判断（3.2 的归属推导除外）。 */
export type SessionId = string

export interface SessionRef {
  ownerDid: DID
  sessionId: SessionId
}

export type EntityType = 'person' | 'agent' | 'group' | 'service'

/** PRD §6.5 / §6.6：域内实体可管理，域外实体只读 + 轻量标注。 */
export type EntityDomain = 'managed' | 'external'
```

`EntityType` 与 `EntityDomain` 的判定顺序（前端 `resolveEntityKind()`）：

| 条件 | type | domain |
|------|------|--------|
| 会话的群消息或 `group:<did>` tag 提供群归属证据 | `group` | 沿用 DID / 联系人的域判定；不授予管理权 |
| DID method 为 `did:msgtunnel:*` 且 `account_type` 为 `group` / `channel` | `group` | `external` |
| DID method 为 `did:msgtunnel:*` 且 `account_type` 为 `user` / `addr` | `person` | `external` |
| DID 命中 zone 内 agent 注册（或 `Contact.tags` 含 `agent`） | `agent` | `managed` |
| DID 为系统服务（`msg-center` / `scheduler` / `task-mgr` 等） | `service` | `managed` |
| DID method 为 `did:bns:*` 且属于本 zone | `person` | `managed` |
| 其余 | `person` | `external` |

`domain` 决定 Panel C 的能力：`external` 只暴露备注 / 标签 / 只读来源信息；`managed` 才允许跳转管理页。

### 3.2 Entity

Entity 是 UI 聚合模型，由以下数据合并派生；新增会话登记 / 能力数据是待实现契约，不能从三路现有接口完整推断：

```text
contact.list_contacts   → Contact[]        身份、备注、绑定、访问级别
msg.list_sessions       → SessionSummary[] 活跃度、未读、最近一条消息
会话登记 / 连接能力       → 待实现契约       空会话、稳定绑定、创建与发送能力
```

Self-host Group v2 的群目录、成员与能力按 §3.7 加载（`group.list_by_member` 等，仅 self 视角）。外部群继续从联系人和会话消息派生。

```ts
export interface Entity {
  /** 规范化 DID。经 contact.resolve_canonical_did 处理，别名 DID 不会产生重复实体。 */
  id: EntityId
  type: EntityType
  domain: EntityDomain
  /** 当前 owner 到该实体的手工创建策略与有效能力，见 3.3.3。 */
  sessionCreation: EntitySessionCreation
  /** 实体名优先采用联系人名称或群名。打开缺少联系人名称的私聊时，按对端 DID 查询公开资料。缺少资料时采用已知的对端姓名或 DID 友好名（如 demo）。完整 DID 在实体详情显示。 */
  name: string
  /** 头像优先采用 Contact.avatar，也可来自对端公开资料。会话头的头像跨两行，右侧的实体名与会话标题左对齐。HubAvatar 负责展示可加载的图片、姓名首字或类型图标。 */
  avatar?: string

  /** 单行状态说明，如 "online" / "12 members" / "last seen 2h ago"。由 presence 与实体类型派生。 */
  statusText?: string
  /** 在线态。仅 managed 实体可信；external 实体恒为 undefined。 */
  isOnline?: boolean

  /** 置顶。UI 侧属性，落在当前 owner 下实体主 session 的 ui_session KV；无 Session 时缺省 false。 */
  isPinned?: boolean
  /** 静音。同上。静音仅影响提醒与 badge 配色，不影响 unreadCount 计数。 */
  isMuted?: boolean
  /** 该实体下所有可见 session 的 unread_count 之和。 */
  unreadCount: number

  /** 过滤标签。合并 Contact.tags 与 UI 本地标签，去重后按字典序。 */
  tags: string[]

  /** 最近一条消息摘要。由 lastActivitySessionId 对应 SessionSummary.last_record 派生，不独立存储。 */
  lastMessage?: MessagePreview
  /** max(session.updated_at_ms)。实体列表默认排序键。 */
  lastActiveAt: number
  /** 最近活动的 session；点击实体按 §3.3.3 的默认会话规则打开，空会话允许没有 lastMessage。 */
  lastActivitySessionId?: SessionId

  /** 该实体下可见 session 数。等于 1 时 ConversationView 隐藏 Session 入口。 */
  sessionCount: number

  /** 子实体（PRD §6.2）。具有独立 DID 的 subgroup / topic、服务下的房间。 */
  children?: Entity[]
  /** 子实体呈现方式：inline 原地展开（PRD §7.7 推荐），drilldown 替换列表。 */
  childrenMode?: EntityChildrenMode
  /** drilldown 面板的分组配置。 */
  childrenSections?: EntityChildrenSection[]
  /** drilldown 总览卡片描述。 */
  drilldownDescription?: string

  /** 协议来源标签集合，如 ['buckyos'] / ['telegram','email']。来自 AccountBinding.platform 与 ingress.platform。 */
  sources: string[]
}

export type EntityChildrenMode = 'inline' | 'drilldown'

export interface EntityChildrenSection {
  id: string
  title: string
  description?: string
  childIds: EntityId[]
}

export interface MessagePreview {
  /** 群会话展示发送者前缀；单聊为 undefined。 */
  senderName?: string
  /** 纯文本摘要。非文本消息由 3.5 节的 summarize 规则生成，禁止直接塞入 HTML/Markdown 原文。 */
  text: string
  timestamp: number
}
```

#### 3.2.1 session → entity 归属推导

`resolveEntityDid(summary: SessionSummary, ownerDid: DID): EntityId | null`：

目标优先使用后端会话登记的对端 / 群 DID（群 host 写入的登记行 `origin = 'group'`，`peer_did` 为群 DID），再通过当前 owner 的联系人关系归一展示身份；
这不改变原始消息 DID、Session ID 或绑定的发送目标。当前没有登记时才使用下表：

| `session_id` 形态 | 后端来源 | 实体 DID |
|---|---|---|
| `dm:<did>` | `derive_session_id` 分支 4 | `contact.resolve_canonical_did(<did>)` |
| 可在群集合中命中的 DID | 分支 2 | 该 group DID |
| 其他任意字符串（to_session / correlation_id） | 分支 1、3 | 群消息从 `last_record.msg.to` 识别群目标；普通单目标消息从原始 `msg.from/to` 识别相对 owner 的对端，再 `resolve_canonical_did`；对象或归属证据不足时进入未归类分组 |
| 无 `last_record` 且不匹配上述任一形态 | — | 归入 `unassigned` 桶，见下 |

无法归属的 Session 不得丢弃：令 `entityId = null`，在实体列表旁的“未归类会话”分组呈现。
该分组是 UI 容器，不是 Entity，不分配伪 DID，不可作为发送目标；其会话仍可按 owner 与 Session ID 只读打开。
原 v0.1 的 `urn:buckyos:messagehub:unassigned` 不再冒充可寻址实体。
多目标消息无法唯一确定对端 / 群时也进入该分组，不能随意取一个收件人。

`MailboxRecord.to` 是本地投递引用：所有入站箱均写 owner，`SENT` 只保存原始 `msg.to` 的第一项。
因此它不能恢复完整收件人集合；群消息复制到成员 `INBOX` 后也不能用它识别群。
当前后端还会通过 `group:<did>` tag 标注成员副本，但原始消息与标签只能提供展示归属证据，
不能代替稳定发送绑定。验收须覆盖同一具名会话最后一条消息由出站变入站，实体归属保持不变。

#### 3.2.2 子实体来源

| 子实体场景 | 后端来源 | childrenMode |
|---|---|---|
| 聚合型服务实体（如 Release Hub）下的房间 / agent / 系统 | 前端配置 + `childrenSections` | `drilldown` |

子实体 **不是** Session（PRD §9.4）：子实体持久存在于实体层级，Session 是实体下的上下文容器。
父项自身会话与子项会话分别归属；子项即使在父项下展示，也只在未读全局聚合中计数一次。

### 3.3 EntitySession

```ts
export type SessionKind = 'chat' | 'task' | 'workspace'

export interface EntitySession {
  /** 后端 session_id 原值。 */
  id: SessionId
  /** 会话所属身份；与 id 组成完整引用键。 */
  ownerDid: DID
  /** 当前 owner 视角下的对端 / 群；null 表示未归类。 */
  entityId: EntityId | null
  /** 稳定连接绑定，不能用 source 或最近一条消息替代。 */
  binding: SessionBinding
  /** 会话创建来源，与 kind 和 source 分开。 */
  origin: 'manual' | 'connection' | 'remote_context' | 'unknown'
  /** owner 本地会话生命周期；不使用 RecipientState 表达。后端待实现。 */
  lifecycle: 'active' | 'archived'
  createdAt: number
  /** 当前 viewer / owner 视角下的有效访问能力，见 3.3.4。 */
  access: SessionAccess

  /** 展示标题，来源见 3.3.1。永远非空。 */
  title: string
  /** 标题来源，决定回落标题与来源图标；重命名能力由 access.canEditPresentation 决定。 */
  titleSource: SessionTitleSource

  /** 会话类型，决定 Conversation View 的渲染形态（PRD §6.4 / §11）。当前仅 chat 有完整实现。 */
  kind: SessionKind
  /** 协议来源，如 'buckyos' / 'telegram' / 'linear'。驱动 SessionSidebar 的前导图标与配色。 */
  source?: string

  unreadCount: number
  /** 最后有效消息活动时间；空会话初始化为创建时间。不得直接映射 SessionSummary.updated_at_ms。 */
  lastActiveAt: number
  /** 该会话最近一条消息摘要，供 Session 列表二行展示（当前原型未展示，字段为已定义可选项）。 */
  lastMessage?: MessagePreview

  /** 该会话最近一条出站消息的聚合投递状态。用于在 Session 列表上暴露发送失败。 */
  lastDelivery?: SessionDeliveryOverall

  isPinned?: boolean
  isMuted?: boolean
}

export type SessionTitleSource =
  /** 用户在 ui_session KV 里显式重命名过 */
  | 'user'
  /** 来自权威 SessionSharedState.title */
  | 'shared'
  /** 来自 msg.thread.topic */
  | 'topic'
  /** 来自协议来源，如 "Telegram" */
  | 'platform'
  /** dm: 前缀会话的默认标题 */
  | 'direct'
  /** 群会话默认标题（等同群名） */
  | 'group'
  /** 无消息且无来源标题时的本地化占位标题 */
  | 'fallback'
```

#### 3.3.1 title 派生优先级

1. `ui_session.get_state(session_id, 'ui.title')` → `titleSource: 'user'`
2. 权威 `SessionSharedState.title` → `'shared'`
3. `last_record.msg.thread.topic` → `'topic'`
4. `session_id` 形如 `dm:*` → i18n `messagehub.session.direct`（"Direct Message"）→ `'direct'`
5. 群的默认 Session（id 为群 DID）→ i18n `messagehub.session.groupMain`；具名 Group Session → `group.list_sessions` 的共享标题，未知时群名 → `'group'`
6. 有来源平台 → 平台展示名 → `'platform'`
7. 其余（含新建空会话）→ i18n `messagehub.session.untitled`（“未命名会话”）→ `'fallback'`

`ui.title` 只改本人的显示，不产生共享日志。修改共享标题必须调用权威状态修改能力，
产生 `session.title_changed` Action Log；不能改写 `thread.topic` 或历史消息标题来模拟状态更新。

**原型中的 `isActive` 字段废弃。** 活跃态由 `MessageHubViewState.selectedSessionId` 单独判定，
不再作为数据字段下发——原型里它已经没有任何消费点。

#### 3.3.2 Session 与连接绑定（目标契约，后端待补齐）

```ts
export type SessionBinding =
  | { kind: 'native'; targetDid: DID }
  | { kind: 'tunnel'; tunnelInstanceId: string; endpointDid: DID
      remoteContextId?: string; supportsMultipleSessions: boolean
      canCreateRemoteSession: boolean }
  | { kind: 'unknown' }
```

- 连接范围是 `(ownerDid, 对端端点, tunnelInstanceId)`，不是平台名称；实例可服务多个实体。
  `entityId` 是聚合展示身份，`endpointDid` 是此 Session 确定的外部发送目标；群会话指向群端点。
- 多 Session 连接再用稳定的远端上下文 ID 区分。同名标题 / topic 不能跨连接合并；
  `remoteContextId` 缺省仅表示该连接的默认上下文，未知映射必须标成 `unknown`。
- 联系人合并只改变实体展示归类，不重写 Session 绑定。新消息、出入站方向变化和重启均不得改变绑定。
- 建立连接即登记默认空 Session；远端上下文重复发现需幂等。手工创建也须先持久登记，
  第一条消息到达后沿用同一 Session ID。不能通过虚构消息或仅写 `ui.title` 来冒充会话创建。
- 连接移除不删除历史；禁止发送及自动换路。`source` / `AccountBinding` 仅供展示或显式选择，
  无法证明当前 Session 的稳定绑定时保持只读。

#### 3.3.3 实体级手工创建能力

```ts
export interface EntitySessionCreation {
  canCreate: boolean
  unavailableReason?: string
}
```

没有按实体保存的创建策略。实体详情按 tunnel 列出只读标签「支持手动创建会话」/「不支持手动创建会话」（`entity-tunnels`），取自该 tunnel 的 `supportsMultipleSessions && canCreateRemoteSession`（`tunnelSupportsManualSessions`）；没有 tunnel 的实体不显示这一栏。打开详情不写任何策略。

入口还可以再带 `messageId`（原锚点消息的 ObjId，见 §3.5.4）：仅当 `sessionId` 指向的 Session 存在时生效。

入口（`/messagehub` 的查询参数、桌面 launch payload）可以带 `sessionId`：该 owner 视图中存在这个 Session（active 或 archived）时直接打开它，不再解析默认会话；没有 `entityId` 时进入这个 Session 所属的实体；找不到时按没有 `sessionId` 处理。实体点击和带 `entityId` 的入口统一调用 `ensureDefaultSession`：Person / Group / Service 只选择 active 会话，按 `lastActiveAt` 降序、ID 升序选择，可以是已有的外部会话，置顶不影响；Agent 的规则见 §3.3.7。缺失时先继续查询分页，再在连接能力允许的情况下登记空会话并进入；观察模式不创建。同一 viewer/owner/entity 的并发请求合并，切换实体后忽略旧请求的界面跳转。
`canCreate` 是当前视角、后端授权与所选连接能力共同计算的结果；多连接时在提交前明确选定连接，
并重新校验对应能力。在 tunnel 中新建还要求 `supportsMultipleSessions && canCreateRemoteSession`。
原生 Agent 会话不要求外部 tunnel 存在。创建入口不能解除已有 Session 的只读模式。
Agent 观察视角中 `canCreate = false`。

#### 3.3.4 会话读写能力

```ts
export interface SessionAccess {
  canRead: boolean
  /** 服务端授权与连接发送能力；不含页面内的 tunnel 风险确认。 */
  canSend: boolean
  /** 当前 owner 本地会话归档、恢复、删除能力。 */
  canManage: boolean
  mode: 'read_only' | 'read_write'
  canEnableWrite: boolean
  canEditPresentation: boolean
  canEditSharedState: boolean
  canEditOwnMemberState: boolean
  readOnlyReason?: 'agent_observer' | 'tunnel_default' | 'permission_denied'
    | 'transport_unavailable' | 'platform_read_only' | 'binding_unknown'
}
```

以上字段是有效能力投影，不是 UI 可随意写回的权限开关：

| 场景 | mode | canEnableWrite |
|---|---|---|
| 用户自己的原生 Session，目标明确且有发送权限 | `read_write` | `false` |
| tunnel 默认观察，绑定、出站能力与权限均满足 | `read_only` | `true` |
| tunnel 写入风险已确认，能力仍有效 | `read_write` | `false` |
| Agent 观察、权限不足、平台只读、连接失效或绑定未知 | `read_only` | `false` |

启用 tunnel 写入前提示：“从 MessageHub 写入可能造成另一个软件中的会话历史记录错误或不一致。”
取消不改变状态；确认仅对当前 `(viewerDid, ownerDid, sessionId)` 生效，并持续显示来源与写入状态。
首期确认只存在页面内存中，刷新、切换 owner 或绑定变化时清除；用户可恢复只读。
发送时重新校验能力。`canEditPresentation` 独立判断；用户自己的 tunnel 会话只读并不禁止本地重命名，
Agent 观察则连展示配置、已读、草稿都不能写入。后续代 Agent 发送另行定义授权，不复用 tunnel 风险确认。

`canEditSharedState` / `canEditOwnMemberState` 是独立的状态编辑能力，不由 Composer 模式推断；
它们只表示有可编辑字段，具体 patch 仍按字段权限校验。Agent 观察及能力未知时均为 false。

以上是目标字段，当前 mock `SessionAccess` 尚无 `canRead/canSend`，且自己的 native Session
会默认可写、可编辑共享和成员状态；该规则不能沿用到真实接入。native 也可能没有路由或没有群发言权限。
群会话发言能力按 §3.7 由 `group.check_access(session.post)` 判定，结果未知时只读。
`Entity.domain` 和持有本地历史均不授予管理权。
原生目标无路由 / 路由变化、群只读、字段权限未知都须呈现具体原因；发送服务仍在提交时校验。
`canRead=false` 显示拒绝态；Agent 观察可经授权读取，但以上所有写入能力均为 false。

#### 3.3.5 整体状态与成员状态（后端目标；原型已模拟）

完整 schema、权限与持久化规则统一定义在
[Session State 与 Action Log](../../../../../../design/message_hub/Session%20State%20and%20Action%20Log.md)。

- `SessionSharedState`：逻辑会话的共享标题 / 说明等，由有权限者修改。
- `SessionMemberState`：成员 DID 在指定会话中的昵称等，默认每位成员可改自己的允许字段。
  临时昵称只限本会话生效，但仍持久保存；不改全局实体名，不授予修改成员资格 / 角色的能力。
- 本地 `(ownerDid, sessionId)` 通过登记关联权威 `SessionStateRef`；同一逻辑会话的不同 owner
  视角读取同一份已确认状态，不能各自生成一份互相冲突的“共享状态”。
- `SessionRuntimeState`：typing / active / status_line 等可过期状态，与上述持久状态分开。
  Telegram 已有运行态同步，不表示共享 / 成员状态契约已经实现。
- `ui.*`：个人展示偏好。共享标题修改、成员昵称修改、个人显示标题修改是三种不同操作。

快照携带 revision，修改携带 expected_revision 与幂等键；只提交真实生效的变更并记录日志。
本节不要求添加组件、表单或原型交互，也不将目标类型提前写进当前协议镜像。

#### 3.3.6 会话浮动面板（Session Panel，2026-10-04）

会话历史顶部可选的浮动面板（`components/conversation/SessionPanel.tsx`），没有内容时不渲染。折叠态最多三行文本高
（标题一行，字段一行，正文占余下行并截断）；内容超出或带自定义内容时出现展开按钮，展开后显示全部字段、
全文与自定义内容（最高 50vh，内部滚动）。折叠高度作为历史列表的顶部留白（`topInset`），首屏消息不被遮挡。

内容来源按优先级取一个：

1. `EntitySession.panel?: SessionPanelInfo`：宿主 / 会话类型定义的内容（例如工单状态）。
   `{ title, text?, fields?: { label, value, tone?: 'success' | 'warning' | 'danger' }[] }`。
   **后端目标契约**：当前只有 mock 提供（Release Hub 的工单面板），真实投影不产生该字段；
   `ConversationView.sessionPanelDetails` 可再传入任意 ReactNode，仅在展开态显示。
2. 置顶消息：`SessionPreferences.pinnedMessage?: PinnedMessage | null`，
   `{ id: 消息 obj id, text（≤ 2000 字符的正文快照；无正文时为附件名）, senderDid, createdAt }`。
   这是 owner 个人偏好（`ui.pinned_message`，见 §4.4），不是群共享置顶；面板关闭按钮 = 取消置顶，观察模式只读。
   保存的是快照：消息之后被编辑 / 撤回不会回写面板；本人删除该消息时一并取消置顶。

#### 3.3.7 Agent 的默认会话（2026-11-23）

用户和每个 Agent 总有一个默认会话，记在 msg-center：它是 Agent 的主入口，也是这个 Agent 的通知去的地方（`System Notify.md` §3）。只在本人视角下成立，观察视角不用。选哪个、要不要新建都由 msg-center 决定，Desktop 只取结果。

- **取默认会话**（`msg.get_default_session`）：有记录就是它；还没有记录时，取用户和这个 Agent 最早的、不是 App 建立的 native 会话，没有就新建一个，记下来；记录的会话被删除之后，新建一个代替，不改用别的会话。由 msg-center 选定的和用户自己设的没有区别。
- `ensureDefaultSession`（点击实体、带 `entityId` 的入口）取默认会话（`agentDefaultSession`），不在已加载列表里的用 `msg.get_session_state` 登记进来，归档的恢复。取不到时按加载失败处理，可以重试。刚新建的会话在 Agent 整体静音时继承 `ui.muted`（§4.4）。
- `defaultSession(context, agent)` 是本地已知的记录，不知道时为 null。`loadConversations` 读 `msg.list_conversations`（只读，不新建），进入 Agent 时和之后每分钟读一次。
- 删除默认会话后本地即为 null，视图留在别的会话；没有别的会话时立即按主入口再取一次。下次从主入口进入，打开的是新建的默认会话。
- **渠道会话**（`channelSessions`）：Agent 在 Telegram 等平台上和用户的对话，记在 Agent 的信箱里，列在这个 Agent 的 Session 列表里，`ownerDid` 是 Agent（`isChannelSession`）。历史、实时更新、附件和消息详情都按 `readingContext`（以观察者身份读 Agent 的信箱）读；显示取用户一侧，用户自己的消息在右。它只读（`reason.channel`），不能归档、删除、静音或清空，可以设为默认；它是默认会话时主入口打开的就是它。`store.sessions` 不含渠道会话。
- 要写的地方（转发、`ConversationBackend.ensureDefaultSession`）带 `writable`（`msg.get_default_session { native: true }`）：默认会话是渠道会话时取一个 native 会话，默认不变。实体置顶在默认会话是渠道会话时写第一个自己的会话。
- **设为默认**：会话详情的「默认会话」一节、新建会话对话框的勾选、`/new`。Session 列表用徽标标出当前的默认会话。
- **离开渠道**：默认会话原来是渠道会话时，以上三处都先用 `confirmDefaultChange` 说明哪个渠道不再收到这个 Agent 的系统通知。确认才改；取消时新会话照常创建、默认不变，「设为默认」则什么都不做。
- **`/new`**：在用户自己和 Agent 建的会话里（`origin` 为 `manual`、没有 `ui.source`、native、可写），输入恰好是 `/new`（去掉首尾空白，没有附件、回复或编辑）时，MessageHub 新建一个空名称的会话、设为默认并切过去，文字不发送；Agent 正在处理前一条消息时也可以。其它会话（App 建立的、渠道、群、`dm:`）原样发出，`/clean` 在哪里都原样发出。新会话的记忆模式是正常，不继承。
- **记忆模式**（`Session.memoryMode`，`msg.create_session { memory_mode }`）：`normal` / `no_write` / `no_read_write`，创建时选，之后不改；会话详情用徽标标出非正常的模式。

### 3.4 EntityDetail

```ts
export interface EntityDetail extends Entity {
  /** 简介。Contact 无对应字段时取 GroupDoc.description。 */
  bio?: string
  /** 用户备注，可编辑，写回 contact.update_contact 的 ContactPatch.note。 */
  note?: string
  /** 协议账号绑定。 */
  bindings: AccountBinding[]
  /** 群成员数，仅 type === 'group' 时有值。v2 群的成员由 §3.7 的群面板（`group.list_members`）展示。 */
  memberCount?: number
  /** 访问级别，决定详情页的权限区块与「拉黑 / 临时授权」动作。 */
  accessLevel: AccessGroupLevel
  /** 联系人来源，用于区分自动推断出的影子联系人与用户手工创建的联系人。 */
  contactSource?: ContactSource
  /** 身份是否已验证。影响详情页的信任提示。 */
  isVerified: boolean
  createdAt?: number
}

export interface AccountBinding {
  platform: string
  accountId: string
  /** 面向用户展示的账号标识，如 '@alice_chen'。 */
  displayId: string
  /** 平台侧实体类型：user / group / channel / addr。空串表示非 tunnel 端点绑定。 */
  accountType?: string
  /** 该绑定投影出的影子端点 DID（did:msgtunnel:*）。回复外部平台消息时的目标。 */
  endpointDid?: DID
  lastActiveAt?: number
}

export type AccessGroupLevel = 'block' | 'stranger' | 'temporary' | 'allow'
export type ContactSource = 'manual_import' | 'manual_create' | 'auto_inferred' | 'shared'
```

相比原型：`bindings` 由可选改为必填（空数组表示无绑定，避免 `undefined` 与 `[]` 双态判断）；
新增 `accessLevel` / `isVerified` / `contactSource`，这三项是后端 `Contact` 已有、而 PRD §12.4/§15.1
的权限差异化要求必须消费的字段。

### 3.5 会话消息模型

内容渲染继续消费完整 `MsgObject`，保留未知格式的原始载荷。同时，投影必须保留该 owner 的记录上下文，
不能把 `SessionMessageItem` 压缩成正文和一个投递图标。内容对象、邮箱记录、投递 / 回执有各自的标识与状态。
目标在本地 UI meta 中附带记录上下文，不改 Rust 协议；以下扩展尚未在 TS 实现中落地：

```ts
/**
 * UI 提示元数据。Rust 侧把 MsgObject.meta 扁平化到顶层，因此这些 key 直接挂在 MsgObject 上。
 * 全部由前端投影层（sessionItemToMessageObject）写入，协议侧不产出、也不消费。
 */
export interface MessageUiMeta {
  /** 稳定消息 id。取 SessionMessageItem.record_id。 */
  ui_message_id?: string
  /** 所属会话，用于 reader key 推导与错误归因。 */
  ui_session_id?: SessionId
  /** 本地记录上下文；只存在展示副本，不能写回 MsgObject 或参与内容寻址。 */
  ui_record?: {
    ownerDid: DID
    recordId: string
    msgId: ObjId
    sessionId: SessionId
    direction: SessionMessageDirection
    boxKind: MailboxKind
    sortKey: number
    recipientState?: RecipientState
    delivery?: SessionDeliveryView
  }
  /** 展示用发送者名。取 MailboxRecord.from_name，缺失时回落到 DID。 */
  ui_sender_name?: string
  /** 便捷展示提示；完整投递事实保存在 ui_record.delivery。 */
  ui_delivery_status?: MessageDeliveryStatus
  /** 标记该条目应渲染为状态 pill 而非消息气泡。 */
  ui_item_kind?: 'status'
  /** 状态类型。 */
  ui_status_type?: ConversationStatusType
  /** 待发气泡（§4.2）：提交时的 localId；仍在 Composer 队列里等待时带 ui_staged。 */
  ui_local_id?: string
  ui_staged?: boolean
  /** 待发附件消息的进度：排队 / 准备 / 上传字节数。 */
  ui_upload?: { phase: 'queued' } | { phase: 'preparing' } | { phase: 'uploading'; loaded: number; total: number }
}

export type MessageDeliveryStatus =
  | 'sending' | 'sent' | 'delivered' | 'read' | 'failed'

export type ConversationStatusType =
  | 'typing' | 'processing' | 'disconnected' | 'info'
```

`recordId` 用于更新阅读状态与定位本地条目，`msgId` 用于对象引用、回执查询及提交后的对账，
`direction` 用于 owner 视角的收发方向，不能仅用 `msg.from === owner` 推断；群成员副本尤其如此。
回执另按消息、群与 reader 身份保存，不覆写 recipientState 或 delivery。viewer 作用域由 reader / store context 提供。
`ui_sender_name` 仅在有可信名称时补充；当前 `SessionMessageItem` 没有 `from_name`，可从联系人投影或 DID 回落。
所有 `ui_*` 都是派生展示信息，发送时从输入与确定绑定构造新对象，不转发带 UI meta 的展示副本。

`SessionDeliveryOverall → MessageDeliveryStatus` 映射：

| 后端 | UI | 说明 |
|---|---|---|
| `sending` | `sending` | 存在 WAIT / SENDING 目标 |
| `delivered` | `delivered` | 全部目标 SENT |
| `partial_failed` | `failed`（当前图标） | 必须标明部分失败并可展开 per_target，不能丢掉已成功目标 |
| `failed` | `failed` | 无待投递 / 已成功目标，其余目标均为 FAILED/DEAD，以实际聚合实现为准 |
| 无 `delivery` 字段 | `undefined` | 入站消息不显示投递图标 |

当前 `sessionApiReader.ts` 只实现图标转换，丢弃了完整 delivery 与记录上下文；详情展开尚未实现。
投递详情须保留 `target_did/state/attempts/external_msg_id/last_error`，展示失败原因、可重试性及
`duplicate_risk`；不要从 `SENT` mailbox 或 RPC 成功推断已送达。
`read` 只来自明确 reader 的 `READED` 回执，不能把 READING、ACCEPTED 或 delivery.delivered 当成已读。
群聊展示各 reader 的回执，不把一个成员已读聚合成全员已读。当前回执服务必须传 `group_id`，
且仅存内存，尚无完整的私聊回执与重启恢复契约；这些场景保持未知，见 §6.5。

#### 3.5.1 渲染器可识别的内容类型

渲染器按顺序尝试，第一个返回非空的胜出（`renderers.tsx`）：

| 渲染器 | 触发条件 | 消费字段 |
|---|---|---|
| `VoiceMessage` | `messageVoice()` 读出 `voice`、内容未被 edit 替换、`content.refs` 恰有一个 `data_obj` 且有 `ObjectAccess` | `voice`、`refs[0]`、`content.content`（caption），见 §3.5.7 |
| `AttachmentMessage` | `content.refs` 中存在 `data_obj`：已注册 `ObjectAccess` 的对象引用，或 `uri_hint` 为 HTTP(S) 图片 URL | `refs[]`、`content.content`（caption） |
| `BigEmojiMessage` | 文本格式、无 refs，正文只有 1–3 个 emoji（`emojiOnlyCount`，空白忽略；无 U+FE0F 的文本样式符号如 `©` 不算） | `content.content`，无气泡、按个数放大 |
| `renderTextMessage` | `content.format` ∈ `text/plain` / `text/markdown` / `text/html` | `content.content` |
| `renderFallbackMessage` | 其余 | `content.format`、`content.content` |
| 通知与答题卡片 `NotifyCard` | 系统通知 `notify + buckyos.notify` 或待答私聊 `chat + buckyos.agent.question`（`messageNotify()` 能读出数据） | `machine.data`（`NotifyMessageData`）+ `notify.get` 的状态，见 §3.5.6 |
| 兜底提示 `RouteFallbackMessage` | Agent 发来的消息，`content.machine.intent === 'opendan.route_fallback'`（OpenDAN 在会话里第一次遇到某用途由兜底 / 备选模型回答时发一次） | `content.content`（Agent 语言的提示文案，警告色）；`machine.data` 是 `{kind, usecase, model, replaced?, turn?, at_ms}` |
| 状态 pill | 其余 `kind === 'notify'`，或 `ui_item_kind === 'status'` | 仅保留 status/content |

`text/markdown` 由 `MessageMarkdown.tsx` 渲染（段落与单换行、标题、列表、引用、代码块、表格、强调、链接；链接仅允许 http(s) / mailto）。
Agent 实体会话中对端发来的 `text/plain` 也按 Markdown 渲染，因为 OpenDAN 的 LLM 出口目前把 Markdown 回复标为 `text/plain`；
本人发送的 `text/plain` 保持原文。已知限制：`text/html` 当前按纯文本显示。列表摘要在显示时去除 Markdown 标记。

同一发送者 5 分钟内的连续消息（Action 除外）视为一组：组内间距收紧、群聊只在组首显示发送者名称。

消息操作（悬停栏 / 触屏页脚菜单，`renderers.tsx`）：快捷回应之后是四个图标入口——回复、复制、转发、删除，
其余（编辑、置顶）收在「更多」菜单。

- 复制：写入剪贴板的是显示正文（含编辑后的内容），无正文时为附件名；观察模式同样可用。经 `copyText`（`components/delivery.ts`）写入：嵌入页没有 `clipboard-write` 委派时改用选中文字的旧写法，都被拒绝才提示“复制失败，请手动选择文字复制”。
- 转发：选择目标实体后向其默认 Session 发送一条新消息（`store.forward`：显示正文 + `data_obj` 引用，
  不带 `relates_to` / `mentions` / `machine`，不标注原发送者）；选人用 `PickEntityForm`，其他 App 的分享也用它（§4.2.2）；发送中 / 失败的消息与通知卡片不可转发。
- 删除：君子协议语义——向会话各方发出删除请求（`relates_to.rel = redact`），对端的默认实现会照做，但无法强制。
  群内沿用 `Self-Host-Groupv2.md` §2.6 的规则（本人在撤回窗口内、或具备 `message.redact_any`）；
  非群会话没有 host 裁决，任一方可对任意消息发出请求，收到后本端把目标消息折叠为占位。
  图标点开后是单项确认：可发请求时为「撤回 / 为所有人删除」，否则（群内无权限、已是占位消息）为「仅为我删除」
  （`store.deleteMessage`：`msg.update_record_state(record_id, 'DELETED')`，只影响 owner 自己的 mailbox 记录）。

纯图片 / 视频消息不绘制气泡背景（`data-testid="message-media"`）：媒体直接落在会话画布上，
caption 另起一个气泡，时间等页脚使用画布配色；含文件卡片或其它引用的消息仍用气泡，气泡里正文在上、附件列表在下
（2026-11-11 起；以前附件在正文上方，Agent 回复带产物时要先翻过附件才看到结论）。
类型在对象解析前按文件名判断，解析后以对象信息为准。

附件（`components/conversation/media/`）与 Preview 的集成：

- 每个 `data_obj` 引用映射为 Preview 的宿主 Source（`kind: 'messagehub-object'`，`value: { objId | uri, name, reference }`），
  由 MessageHub 注册的 Source Resolver 经 `ObjectAccess`（真实模式为 msg-center 对象路由，mock 模式为 `mock/objects.ts`）解析；
  `uri_hint` 只作提示。外部 HTTP(S) 图片仅对可信主机内联，其余外链只显示链接。
- 消息流展示：Runtime 可直接解码的图片直接内联原图（GIF 默认自动播放）；视频及不可直接解码的图片走 Preview 缩略图流程
  （`components/preview/thumbnail.ts`：Pipeline `purpose: thumbnail` → 不可用时对 Runtime 可播放的视频截取一帧）；其余为文件卡片。
- 附件描述中的显示宽高决定图片占位，按当前气泡宽度等比缩放，最大 420 × 320。没有尺寸的媒体先使用估算值，内联图片解码后补记自然宽高。
  浏览器按查看者和对象 ID 保存尺寸，可信外链以 URL 为键。每次仅为当前渲染窗口预读 IndexedDB，以便重开会话时在图片内容到达前排版。
- 点击任一附件打开 Preview：默认在 MessageHub 窗口内弹出 Preview Component（Esc / 关闭按钮 / 点击遮罩退出）；
  图片与视频以当前会话已加载的图片/视频为 Session（provider 形式，`navigation: bounded`），文件单独打开。
- 媒体设置（`components/conversation/media/settings.ts`，localStorage `buckyos.messagehub.media.v1`）：`previewTarget: overlay | window`
  （`window` 交给 Preview App，仅桌面窗口内可用）与 `autoplayGif`（关闭后消息流只显示 GIF 首帧）。
- 显示加载、不可用、无权限与重试状态；单个附件失败不隐藏正文或其它引用；`service_did` 引用保留原样显示。
- 其他 Zone 发来的附件（`objectFailure` 按对象路由的状态和正文分类）：读取慢于 1.2 秒显示“正在从对方 Zone 获取”；`api/objects.ts` 按 `Retry-After` 自动重试（拉取中最多 12 次，来源不可达最多 2 次），之后才显示不可用加重试。发送方未接受显示“接受后可查看附件”，不算失败，联系人变化后自动重新读取。目录（415）、超限（413）、校验失败（502）说明原因，不提供重试。卡片只取描述：描述带 `remote` 时视频不生成缩略图，点击后才下载，图片照旧在渲染时取内容。
- 文件卡片右侧和视频 / 缩略图下方的文件名行带下载按钮（2026-10-12）：经 `ObjectAccess.contentUrl` 取内容后以原文件名下载，
  不打开预览；取内容失败时按钮转为“下载失败 · 重试”。
- 待发附件消息在附件下方显示进度条与文字（排队 / 处理中 / 上传百分比与字节数），附件本身半透明，完成后恢复。

`kind=notify` 不能一概作为 typing 等易失运行态：带 `buckyos.notify` 的持久通知渲染为通知卡片（§3.5.6），
计入会话活跃；只有其余的 `notify`（原型里的运行态条目）才是状态 pill。

#### 3.5.2 摘要生成规则（`MessagePreview.text`）

Entity / Session 列表的摘要必须由消息对象派生，不得由后端另发一份文本：

协议序列化会省略空正文的 `content.content` 字段；前端类型将其声明为可选，渲染、摘要和消息活动判断均按空字符串处理。纯附件消息通过 `content.refs` 展示，不要求正文存在。

登录身份使用 `user.get` 返回的用户档案 DID，不按用户名生成 DID。带 `zone_user` 标签的联系人是普通用户；Agent 类型取自 Agent 列表或明确的 Agent 标签，不根据 `did:web` 域名推断。

| 消息形态 | 摘要 |
|---|---|
| 文本类 | `content.content` 首行，截断至 120 字符 |
| 语音消息（`voice`，无正文） | i18n `messagehub.preview.voice` + 时长 `m:ss`；会话内的引用、置顶、转发预览用 `🎤 m:ss`，纯语音消息不提供“复制” |
| 图片引用 | i18n `messagehub.preview.image` + `refs[0].label`（若有） |
| 其他 format | i18n `messagehub.preview.attachment` + `content.format` |
| 易失状态消息（typing / processing 等） | 不参与摘要，跳过取上一条非状态消息 |
| Action Log（持久 event） | 使用其可读摘要，不能按易失状态丢弃 |
| 无 `last_record.msg` | i18n `messagehub.preview.unavailable` |

#### 3.5.3 Action Log Message（目标数据契约）

Action Message（本文亦称 Action Log Message）是 MessageObject 的可识别业务子类型。
Session / 实体状态变更复用标准已有的 `MsgObject.kind = 'event'` 与
`content.machine.intent = 'buckyos.action_log'`，结构化字段见状态与日志主文档 §4。
`event` 与 `machine.intent/data` 已存在，`buckyos.action_log` 判别值及 payload 是本设计的新增约定；
标准没有独立 Action 枚举；原型已在 `sessionModel.ts` 与 `renderers.tsx` 实现判别、专用渲染及未知版本回落。
必须区分目标 Session / 实体、操作者 actor、受影响成员 subject，并保留事件 ID、变更值与可信来源。
例如共享标题更新、会话昵称更新、加入群、主动退群、被管理员移除分别有明确 action。

Action Log 是已确认变化的历史记录，按普通持久消息进入 Session API；
不映射成 `ui_item_kind='status'`，不使用 `ConversationStatusType` 代替业务动作。
原型由 mock 生成日志；Self-host Group v2 的群事件由 host 以 `from = group_did` 的 Action Log 消息写入成员投影，UI 按 action 本地化并把 actor / subject 显示为联系人名（§3.7）。
普通消息提交或历史重放不触发状态写入；更新状态与发布日志由权威服务负责。

后续特殊展示与过滤都以 `kind === 'event' && content.machine?.intent === 'buckyos.action_log'`
作为类别判断，再校验 data 并按其中 action 选择呈现。不要匹配“加入群聊”等文本，也不能把所有 event 都当成 Action。
专用 renderer 位于通用文本 / 图片之前，未知动作保留摘要回落。

“显示 / 隐藏 Action Message”是纯 UI 偏好：在可见投影生成前筛选，不删除 reader 中的原始消息，
不改变后端历史、权威状态、未读数或日志发布。开关本身不触发标已读。
切换过滤时重建可见 entries、时间分隔与 totalCount，原始 messageIndex 与消息稳定 ID 保持不变。
不能只在 renderer 中返回 null，否则当前链会继续调用文本 fallback，或留下虚拟滚动空行。
分类、过滤及 mock 事务已落地；真实状态提交、日志持久发布与 GroupEvent / 平台事件映射仍待实现。

#### 3.5.4 Agent 回复：可编辑气泡、任务区与消息详情（2026-10-04）

协议见 `design/message_hub/Message Center.md` §2.1.1。UI 侧约定：

**有效内容（`components/conversation/history/relations.ts`）**

- `foldMessageRelations` 把 `edit` 折叠到目标消息：`ui_relations.edited = { content: MsgContent, at, edits[] }`。`effectiveContent(message)` 返回最新一次编辑的完整 `MsgContent`，没有编辑时就是原内容；`displayedContent` / `messageSummaryText` 都从它取值。渲染器（`renderers.tsx`）、媒体会话（`media/source.ts`）、复制 / 转发 / 置顶 / 引用预览都读有效内容：格式、附件和 machine 部分随编辑整体替换。
- 锚点不变：气泡的 ObjId（`messageObjId`）、时间线位置、发送时间和 `agent_task` 都取自原消息。
- 忽略的编辑：作者与原消息不同；目标已被撤回（`redacted` 存在时丢弃 `edited`）；目标本身是一条 edit（最终 edit 始终指向原锚点）。edit 先于原消息到达、重复到达都得到同一结果；只加载到 edit 而原消息不在已加载历史里时，这条 edit 不成行也不折叠。
- `messageAgentTaskId(message)`（`protocol/msgobj.ts`）只从非 edit 的消息上读取 `agent_task.task_id`，格式不对返回 `undefined`。

**任务缓存（`components/conversation/tasks/taskWatch.ts` 的 `TaskWatch`，单例 `getTaskWatch()`）**

- 数据源 `TaskWatchSource`（`src/api/task_mgr.ts` 的 `createTaskWatchSource()`，mock 为 `mock/tasks.ts`）：`getTask` / `getSubtasks` / `listEvents` / `subscribe('task' | 'tree')`，用登录用户自己的 TaskMgr 权限，不走 Task Center 的全量列表。
- `watch(taskId)`：按 task_id 引用计数，已挂载的气泡共享一份快照和一个 `/obj/taskmgr/<id>/changed` 订阅。摘要 = task 本身 + 直接子任务第一页（20 条，用于计数和判断是否有子任务）。事件只是“重读”提示；同时有退避轮询兜底（2s → 30s，连续 120 次无新 revision 或 6 次失败后停止轮询，订阅保留）；比缓存 revision 旧的应答被丢弃；并发读上限 4，单次读 10s 超时。
- 终态收敛：task 为 `Terminal` 且已加载的直接子任务全部 `Terminal` 后，取消订阅并停止轮询；之后重新进入视口直接用缓存，不再读也不再订阅。`denied` / `missing` 同样不再跟踪。
- `watchTree(rootId)`（气泡展开或消息详情打开时）：订阅 `/obj/taskmgr/<root_id>/tree`，`expandNode` 逐层懒加载、`loadChildren(id, true)` 翻页、`loadEvents` 读事件；最后一个使用者离开时取消订阅并丢弃更深层节点和事件。
- 消息详情在 `ProgressReported` 事件旁显示该次上报的 `completed/total`。仅取该事件 `payload.progress` 中的有效计数，缺失时不解析文案，也不用当前任务进度补填。
- 断线：`online` 与页面重新可见时 `resync()` 对未收敛的 task 补读。读失败但已有快照时标 `stale`。
- 消息侧刷新仍只靠 msg-center `box_changed` + 轮询；TaskMgr 事件只刷新任务区，不产生消息、未读或通知。

**气泡任务区（`components/conversation/tasks/MessageTask.tsx` 的 `MessageTaskArea`，规则在 `taskView.ts`）**

| 情况 | 展示 |
|---|---|
| 无 `agent_task`、读取中、`denied`、`missing`、从未读成功 | 不展示任务区，正文照常 |
| 非终态 | 第 1 行：阶段 + `task.message`；第 2 行：子任务计数（运行中 / 等待中）· 等待原因 · 更新于。不显示百分比 |
| `Waiting` | `ChildTask` → 等待子任务；`Dependency` / `External` → 等待外部依赖；其它 → 等待中 |
| `pending_control` | Cancel → “正在停止…”，直到 runner 上报终态才显示已取消 |
| 终态失败 / 取消 | 失败（带 `error.message`）/ 已取消 |
| 终态成功、无子任务 | 不展示（普通快速回复），只在详情里可见 |
| 终态成功、有子任务 | 折叠摘要：已完成 + “N 个子任务已结束” |
| 终态成功但最终 edit 未到 | “处理完成，回复同步中”。判定：气泡没有 edit，且消息创建时间比 task 完成时间早 2 秒以上，完成后 10 分钟内 |
| 读失败且上次快照非终态（`stale`） | “状态不可用”，不再显示运行中 |

展开按钮显示本 Turn 的 task tree（节点状态、名称、简短活动、等待原因，逐层展开、分页加载）。task_id 不出现在气泡里。

**work session 卡片（`components/conversation/worksessions/`，2026-11-02，`notepads/done/messagehub-worksession-ui-todo.md`）**

UI Turn 建出 work session 后，气泡附属 UI 以 work session 为主：`renderers.tsx` 的任务区位置渲染 `MessageAgentWork`，有卡片时显示卡片树，否则仍是上面的 `MessageTaskArea`。Q/A 列表位置不变。

- 什么时候调：气泡有 `agent_task`，task 读成 `opendan.agent_turn/v1`（`input.agent_did / session_id`），且直接子任务第一页非空，才调 Agent 服务的 `session.work_cards {sid, task_id}`（DID → AgentId 与 worklog 共用一次 `agent.list` 解析，按 DID 缓存）。快速回复、纯问答、意图分析进行中（还没有子任务）都不调。这是“不为气泡提前读取日志”的有界例外：只多一次只读调用，且只发生在真的建了子任务的 Turn 上。应答的 `agent_did / session_id / task_id` 必须与请求一致。
- 展示：至少一张卡 → 卡片树替代两行任务区和展开树（task tree 留在消息详情的 task 页）；0 张卡、从未读成功、被拒（无权限、旧 Agent 不认识这个方法）→ 原任务区，不报错。
- 卡片：第 1 行 `状态图标 | 标题 | 运行时间 | 入 · 出 token`，第 2 行 `一句话 | 模型名`。运行时间 `(finished_at_ms ?? now) − created_at_ms`，有运行中的卡时才挂 1 s 计时器；token 还没有 Round 时不显示，plan 卡显示 `subtree_usage`（tooltip 拆 plan 自身 / Todo 合计）；模型名去掉 `@provider` 与 `:variant` 后缀，`llm.` 别名不显示，tooltip 给原始名（多个模型时列出全部）；一句话里老逻辑的英文机器文案（`running <tool>`、`working (…)`、`waiting for N task(s)` / `sub session(s)`、`waiting for input`）本地化，空串按状态给“排队中 / 等待你的回答 / 已暂停 / 已停止”。卡片容器 30rem（不超过气泡），宽度 < 360px（容器查询）时隐藏输入 token 与模型名。
- TodoList（plan）：`▾ TodoList · 已完成/总数`，plan 未结束默认展开、结束后收起；手动选择记在 localStorage `buckyos.messagehub.todoExpanded.v1`（viewer + 锚点 + plan sid，最多 200 条）。绑定了 work session 的 Todo 是缩进一级的 2 行卡（`T02 <标题>`，retry 过加 `#n`），没有绑定的只一行（pending `Circle`、blocked `CircleSlash` + tooltip、cancelled `Ban` + 删除线）。超过 12 条时只显示未结束的和最近结束的 3 条，其余折叠成“还有 N 项”。
- 缓存与刷新：(agentDid, sid, taskId) 一份缓存，挂载中的气泡共享（单例 + `useSyncExternalStore`，最多 200 条）。订阅 `tree:<UI Turn task>`，提示防抖 1 s、两次读至少隔 2 s；至少有一张卡且 `complete = false` 时 15 s 兜底轮询；`complete = true` 后停掉订阅和轮询，之后挂载直接用缓存。0 张卡时只在 tree 提示时重读，UI Turn task 终态后停止。`online` / 页面重新可见立即重读。单次读 10 s 超时。
- 失败：从未成功过 → 原任务区，按 3 s、6 s、12 s 退避自己重试（已结束的 Turn 不会再有 tree 提示），提示也会触发重读，连续 4 次失败后放弃；成功过之后失败 → 沿用上次结果并标 stale（图标停转，第 2 行加“状态可能已过期”），连续 6 次失败后停轮询，提示仍会重读。
- 点击：整张卡 `role=button`（Enter / Space）。`openDetails(message, {target: {agentDid, sessionId}, title, card})` 打开详情的「工作日志」页签，显示该 session 的连续日志（`session.worklog` 不带 `turn`），返回回到 Turn 日志；头部「工作内容」折叠块读 `session.read {sid, worklog: 0, report: true}`：objective、创建时间、runtime / workspace、按模型分列的 token（来自卡片的 `usage.models`）、结束后的报告。

**通用消息详情与 Turn 工作日志（`MessageDetails.tsx`、`components/conversation/worklog/`）**

- 入口：点击气泡（链接、附件、按钮、展开按钮和选中文本各自照常工作）、悬停栏 / 触屏菜单的「详情」图标（testid `message-details`）、聚焦气泡后按 Enter。观察模式同样可用（只读）。
- Agent 消息默认打开「工作日志」页签：`agent_task.task_id` → `get_task.input.{agent_did,session_id,turn}` → `session.worklog`，严格定位此消息对应的 turn。只解释 `opendan.agent_turn/v1`，没有绑定或读不到 task 时给出说明；普通消息仍直接展示消息详情。
- 日志以 seq 从旧到新排列，底部是最新进展；`step.actions` / `assistant_message.tool_calls` 和 `action_result` 按 `(run_id,call_id)` 合成 IN/OUT 卡片。跨页结果暂时独立展示，补齐输入后合并；同一 call 的后续结果覆盖 pending 结果。文本只来自已记录的 assistant/user 内容，不合成推理内容。长输入输出可展开。
- 首次加载 50 条，滚动到顶部或点击按钮向前分页；打开中的视图每 2.5 秒按字节游标补读，终态且追平 committed 后停止。停留底部时跟随新增记录；读旧记录时保持位置并提供「最新进展」。切换消息、关闭详情时丢弃在途响应与计时器。请求失败显示说明并可重试，已有记录保留。
- `children[].created_by_call` 把登记表中的子 session 关联到创建工具调用。点击进入同一 Agent 的子 session 的连续日志（整个 session，不带 turn），可查看它关联的 task 详情并逐层返回；工具结果顶层的结构化 `task_id` 也可进入 task 详情。不从普通输出文本猜测 ID。
- 同源路由：打开一个 worklog 时查询一次 `agent.list` 解析 DID → AgentId，再调用 `/kapi/<agent_id>`；不为气泡提前读取日志，不逐条查询 TaskMgr。`TaskWatchDetail.input` 保留真实 task 输入。TaskMgr 与 OpenDAN 都使用当前登录者权限。
- 「消息详情」页签保留发送者与时间、可复制的消息 ID 与链接、当前有效内容、原消息、编辑记录、投递状态，以及实时任务摘要、task tree、可读事件、结果、产物引用、`origin_ref`、可复制的 task_id。task 不可读 / 已清理 / 读取失败时显示对应说明。Desktop 消息详情宽 640px，小屏使用现有全屏详情布局。
- 寻址：详情以原锚点 ObjId 为键。`?sessionId=…&messageId=…`（launch payload 同名字段，`messageHubMessagePath()` 生成）进入时在桌面布局打开详情并把该行滚入视口；消息不在已加载历史里时 `store.locateMessage` 逐页向前加载（真实后端最多 50 页），仍找不到显示“找不到这条消息”。

**未读**

- edit 没有自己的行：`markRead` 把可见气泡对应的 edit 记录（`editsOf`）一并标为已读；历史面板在气泡新折叠进一条 edit 后会重新上报可见消息。
- 已知缺口：未打开的会话里占位与 edit 都未读时，msg-center 的 `unread_count` 计为 2，UI 无法在不加载历史的情况下修正。

#### 3.5.5 Agent 提问：`agent_ask`、问答折叠与会话输入态（2026-10-11）

来源：`notepads/done/opendan-analyze-user-intent-todo.md` §3.8—§3.9。一次 Turn 里 Agent 可以反问用户，问答都在同一个 Turn 内：

```text
[用户]  帮我把这个项目的文档整理一下
[Agent] P：占位（agent_task；任务区：等待你的回答）
          └ Q1 Agent（thread → P，agent_ask）
          └ A1 用户（thread → P）
          └ Q2 Agent（thread → P，agent_ask，choice）
          └ A2 用户（thread → P，machine: agent_ask.answer）
[Agent] R：P 的 edit（任务区：成功）  ▸ 4 条问答（收起）
```

**协议约定（`protocol/msgobj.ts`）**

- `agent_ask`：问题 Q 上的顶层 meta（与 `agent_task` 同为扁平化的 `meta` 扩展）：

  ```json
  "agent_ask": { "anchor": "<P 的 ObjId；不可编辑频道为空或省略>", "call_id": "<call_id>", "turn": 3,
                 "input": { "kind": "text | choice", "options": [{"id": "a", "label": "…"}], "allow_text": false } }
  ```

  `messageAgentAsk()` 宽松读取：不是对象或缺 `call_id` → 不是问题；edit 上的 `agent_ask` 忽略；`choice` 没有可用选项（id / label 为空、id 重复的丢弃）或 kind 未知 → 按文本问题读。选项问题的正文另附选项列表给不认识 `agent_ask` 的客户端；MessageHub 用 `agentAskQuestionText()` 去掉正文末尾按顺序逐行包含各选项 label 的那几行，对不上就原样显示。
- 回答 A（`buildAgentAskAnswer()`）：正文 = 输入文字或所选 label；总是 `relates_to = {rel: 'thread', target: anchor}`，没有 anchor 时 target = Q 自己（`agentAskTarget()`）；选项回答再带 `content.machine = {intent: 'agent_ask.answer', data: {call_id, option}}`。群会话里回答还带 `mentions = {dids: [提问者]}`（OpenDAN 群桥只收提及它的群消息）。
- 谁读 / 谁忽略：`agent_ask` 只有 MessageHub（输入态、折叠）和发出它的 Agent 关心；`agent_ask.answer` 只是 Agent 的线索（`option`、`in_reply_to_question`），Agent 等待期间收到的下一条消息无论带不带它都是答案。其它客户端与 tunnel 把两者当作普通消息的不透明字段原样传递，读到的是正文。

**问答折叠（`components/conversation/history/relations.ts` 的 `foldMessageRelations` → `foldAgentQuestions`）**

- `thread` 消息的目标是更早的、带 `agent_task` 的锚点（P，或被 edit 成 R 后的同一行）时，以下两种不占独立行，归入锚点的 `ui_relations.thread = [{id, from, senderName?, content, at, agent_ask?, option?, redacted?}]`（时间线顺序；`content` 是该条的有效内容）：
  - 问题：带 `agent_ask` 且发送者是锚点作者；
  - 回答：带 `agent_ask.answer` 的消息，或锚点有未答问题时、提问者以外的人发来的下一条 `thread` 消息。
- 其它回复（没有未答问题时对 Agent 消息的回复、提问者自己的补充、对普通消息的回复）照旧占一行并引用目标。对 Q/A 的 edit / redact 照常折叠进该条（撤回的显示“消息已撤回”）。
- 渲染（`AgentQuestions.tsx`，气泡内任务区下方）：标题“▸ N 条问答”可展开 / 收起；问题显示去掉选项列表的正文，选项问题另列选项，下一条回答选中的那项高亮；用户的回答带左侧色条。
- 默认展开态取自时间线：锚点还没有 edit（Turn 未回复）→ 展开；最终 edit 到达 → 收起。用户手动展开 / 收起后按 viewer 记在本浏览器 `localStorage`（`buckyos.messagehub.qaExpanded.v1`，每个 viewer 最多记 200 个锚点，读写异常时只在本页生效），之后不再随默认值变化。实现与任务区展开态同在 `components/conversation/tasks/index.ts`（`useQaExpanded`）。
- 未读：`markRead` 把可见锚点下折叠的 Q/A 记录（`threadMessagesOf`）一并标为已读；历史面板在锚点新折进一条 Q/A 后重新上报可见消息。消息链接（`messageId`）指向折叠的 Q/A 时找不到对应行（未处理）。

**会话输入态（`components/conversation/input/inputState.ts` 的 `conversationInputState`）**

输入框的样式与目标由会话逻辑决定，不只是用户手动选的回复 / 编辑。目前只有一个来源：

- 判定只看时间线（reader 的 `timeline`：已加载的未折叠消息），不看 TaskMgr：时间线上最新的一条消息是别人发的、带 `agent_ask` 的消息 → **回答态**；否则普通态。用户发出回答后最新一条是用户自己的，自然退出；多设备看同一条时间线，结果一致。
- 不算“消息”的：edit / redact / reaction、事件（action log）、状态条、本地发送失败的消息、已撤回的消息。问题的锚点在问题之后被提问者 edit 过（Turn 的最终回复已到）→ 问题作废，普通态。群会话里只有问题 `mentions` 了的 viewer 进入回答态（建议 Agent 在群里提问时提及请求人）。
- 回答态 / text：横幅“回答 {{agent}} 的提问”+ 问题摘要，**没有取消按钮**，Esc 也不退出；手动选的回复 / 编辑被清除，悬停栏不提供回复、编辑；能发附件。发出的一切都是回答（`relates_to{thread → anchor}`）。
- 回答态 / choice：输入框换成选项列表，点选即发送（正文 = label，带 `agent_ask.answer`）；`allow_text = true` 时多一个“其他…”，切到上面的锁定文本输入，横幅上可“返回选项”。草稿与已选附件保留，退出回答态后回到输入框。
- `/stop`：回答态横幅 / 选项区右上角有“停止任务”，发送纯文本 `/stop`（无 `relates_to`，群里带提及），这是“我不想回答了”的出口；在锁定文本输入里键入 `/stop`（不带附件）同样作为顶层命令发出，而不是回答。之后最新一条是用户的 `/stop`，退出回答态；Agent 侧按现有 stop 路径结束 Turn。
- 任务区：TaskMgr wait reason `code = 'input'`（Turn 在等回答）显示“等待你的回答”，不再重复 runner 的 “waiting for input” 原文。

#### 3.5.6 系统通知：notify 投影、“系统通知”实体与 `?notify=` 深链（2026-10-11）

来源：`notepads/done/opendan-agent-notify-todo.md` §3.1、§3.3、§3.4（N7）；接口契约 `design/message_hub/System Notify.md`、`buckyos-api/src/msg_notify.rs`。

**消息与状态**

- 新版 Ask User 和 Goal 提问使用 `delivery_mode = conversation_only`。消息是 `kind = chat`，带有 `buckyos.agent.question` 和答题引用。沿用普通 IM 已读和既有答题任务，读过仍可回答。问题没有分类主记录，不计入通知列表和角标。旧版 `input` 卡片仍可作答。模型中断的 `opendan.turn.interrupted` 只显示为会话状态行。
- 常规系统通知（Notify）在 msg-center 里是 `kind = notify` 的消息，`content.machine = {intent: 'buckyos.notify', data: NotifyMessageData}`（`protocol/msgobj.ts` 的 `messageNotify()` 宽松读取：缺 `notify_id`、kind 不是 `notice | input`、category 不是 `todo | agent | app`、edit 上的数据 → 不是通知；不认识的控件与不完整的选项丢弃，未知 level 按 `normal`）。`content.content` 是给不认识这个 intent 的客户端（Telegram）看的纯文本，卡片不用它。
- 常规系统通知在用户 INBOX 的分类会话 `sysnotify:todo | agent | app` 里有一条主记录（`home = true`，`from` = 系统通知发送者，即 Zone DID）；Agent 来源的通知还可能按等级另投到用户与该 Agent 的会话里（副本，`home = false`，`from` = Agent DID）。主记录与副本的 `machine.data` 相同。
- **卡片状态不在消息里**。初次加载读取 `notify.get`（`NotifyView`：`status / result / closed_reason / closed_at_ms / acked_by / home / deliveries`）。`notify/watch.ts` 的 `NotifyWatch` 按 `notify_id` 缓存一份状态，主记录与所有副本的卡片读同一份，因此状态一致。被观察（卡片在屏）且未结束时：`input` 订阅 TaskMgr kevent `/obj/taskmgr/<task_id>/changed`（与任务区共用一条 kevent 流，只是“再读一次”的提示），并按 3 s → 30 s 退避轮询（覆盖 `notice` 的已读 / 过期与丢失的事件）；取得完整终态（`answered / dismissed / expired / canceled`）后停止订阅和轮询。页面重新可见或恢复联网时，合并同时发生的恢复请求，等 SDK 确认当前账号后重读仍在观察的未完成卡片。
- 状态：`open`、`read`（只用于 `notice`）未结束；其余四个是最终状态。`notice` 的 `open` 在卡片上显示为“新通知”，`input` 的 `open` 为“待回答”。

**通知卡片（`notify/NotifyCard.tsx`，渲染器顺序在“已撤回”之后、附件之前）**

- 显示：图标（`input` 为问号、`notice` 为铃铛）、真实来源（`source.agent_did` → 实体名，否则 `source.app_id`）+ Goal / Work 信息（`goal_id` → “目标：{operation ?? goal_id}”，`session_id` → “工作：{operation ?? session_id}”，否则 `operation`）、等级 chip、状态 chip、标题、说明、`source.link`（只放行 http(s) 与本 Zone 路径）。
- 原地处理（仅 owner 自己的视角；观察者只看状态）：
  - `input`：`Choice{id: 'option'}` 的每个选项是一个按钮，点选即提交；`TextInput{id: 'text'}` 是多行输入框加“提交”（Ctrl/⌘+Enter 也提交）；另有“忽略”（`action = dismiss`）。提交 = `NotifyWatch.answer()`：先 `get_task` 取最新快照，再 `commit_result{expected_revision}`，结果体与 `NotifyAnswer::to_task_result` 相同：`{kind: 'human', action: 'answer' | 'dismiss', values: {option?, text?}, submitted_by: <登录用户名>, submitted_at}`；`revision_conflict` 重读重试（最多 3 次），任务已结束 / `task_already_completed` 时显示别处已处理及实际结果。
  - 点选后，同一 `notify_id` 的卡片立即显示“提交中”并禁止再次作答。登录恢复、提交前读任务失败或服务端明确拒绝时显示“未提交”，允许用户重试。成功回执里的人工任务结果可直接显示，后到的旧通知或缺失结果的响应不能覆盖它。
  - 提交回包丢失时标记“结果待核对”，已收到成功回执但还缺少答案时标记“已提交”。自动刷新和“重新核对”都先按原 `task_id` 只读查询 `get_task`，必要时再读 `notify.get`。查询失败或仅有 `open` 通知时继续锁定。只有结果未知且用户主动核对时读到任务仍为 `Waiting`、没有结果，才重新允许作答。
  - `notice`：“知道了” → `notify.ack`（状态变为 `read`，按钮消失，“忽略”保留），“忽略” → `notify.dismiss`。
- 结束后显示结果：回答（选项 label 与文字）、提交者（是登录用户时为“你”；`committed_by` 的 App 等于来源 Agent 的 App 时显示“{Agent} 代 {你} 提交”）、时间；忽略 / 过期 / 撤销（`closed_reason` 中 `ask_timeout`、`turn_stopped`、`goal_dropped` 有译文，其余原样）；`notice` 被代为确认时显示 `acked_by`。本次提交输给了别处时多一行“这条通知已在别处先处理，以下是最终结果”。
- 卡片的消息操作按 `card` 模式：不复制、不转发、不置顶、不开详情；可“仅为我删除”。
- **不改变所在会话的输入框**：`conversationInputState` 跳过所有 `kind = notify` 的消息，Agent 会话里的副本既不锁输入框，也不结束正在进行的 `agent_ask` 回答态。

**“系统通知”实体与分类会话**

- 归属：`sysnotify:*` 会话由 msg-center 登记（`origin = 'sysnotify'`，`peer_did` = 系统通知发送者），按 §3.2.1 归到该 DID 的实体。投影（`api/projection.ts`）把这个实体标为 `Entity.systemNotify = true`、`type = 'service'`、`domain = 'managed'`，名称取 i18n “系统通知 / System notifications”，头像为铃铛；它永远不被 §4.1 的隐藏账户规则隐藏。会话标题按分类取 i18n（待办 / Agent / 应用通知），不用登记标题；没有任何记录的分类会话不显示。
- 排序：三个分类会话固定为 待办 → Agent → 应用通知（`sortSessions` 在活动排序后把通知会话按分类重排回原位置）；实体的默认会话是排在最前的那个。实体本身照常按活动时间排在实体列表里。
- 未读：会话未读数即 msg-center 的 `unread_count`（等级规则决定未读落在主记录还是副本），就是“待处理”提示。
- 不是对话：`access()` 返回 `read_only`，原因 `system_notify`；`creationReason()` 对该实体返回 `system_notify`（不能新建会话）；会话里不渲染输入框，也不渲染只读页脚；转发目标列表排除该实体。会话顶部是“全部 / 待处理 / 已处理”筛选（客户端过滤：`useNotifyFilteredReader` 读出已加载时间线里每张卡片的状态，`open / read` 为待处理，其余为已处理，状态未读到的卡片只出现在“全部”里；筛选不持久）。
- `kind = notify` 计入会话活跃（`isMessageActivity`，与 msg-center `owner_session` 一致）；摘要取通知标题（`summarizeMessage` / mock `append`）。

**深链**

- `/messagehub?notify=<notify_id>`（`MessageHubRoute.tsx`）：先等 store 初始化，再 `notify.get` 取 `home = {owner, session_id, record_id, msg_id, from}`，然后按 `entityId = home.from`（实体存在时；否则只给 `sessionId`，由会话自己的实体打开）、`sessionId = home.session_id`、`messageId = home.msg_id` 打开，与 §3.5.4 的消息链接相同（定位并高亮该行），只是不自动打开消息详情（`linkedMessageDetails = false`），卡片原地处理。手机布局直接进入会话视图（Telegram 链接经 SSO 后同样可用）。读不到通知或没有 `home` 时，页顶提示“无法打开这条通知”，MessageHub 照常打开。

**TaskCenter 兼容**：`input` 的 TaskMgr 任务（`human.input/v1`，`input.notify.notify_id`）在 TaskCenter 视图模型里带 `notifyId`；它不进入首页的 approve / reject “System Notifications”卡片，任务列表与详情给出“在 MessageHub 中处理”链接（`/messagehub?notify=<id>`）。列表刷新时也读取 `human.input/v1` 任务的详情，以便已结束的通知任务也能链接。

**Mock**（`mock/notify.ts`）：三个分类会话各有数据——待办（一条待回答、一条已回答），Agent（Work 提问：CodeAssistant 会话 `session-coder-notify` 里的副本 + 主记录；Goal 提问；提醒 `notice`（也有副本）；已回答（Agent 代答）与超时撤销的历史），应用通知（备份完成 `notice`、同步冲突 `input`、已忽略与已过期的历史）。通知与任务状态存在 `localStorage`（`buckyos.messagehub.mock-notify.v1`），同一浏览器的两个标签页共享，`storage` 事件充当 kevent；测试钩子 `window.__messageHubMockNotify`（`configure({commitDelayMs, failNext})`、`answerElsewhere`、`close`、`view`）。

#### 3.5.7 语音消息与表情（2026-10-19，参照 Telegram）

- 协议：语音消息 = 普通附件消息 + 顶层 `meta` 扩展 `voice: { duration_ms, waveform }`（与 `agent_task` / `agent_ask` 同为扁平化的 `meta`，
  msg-center 只保留声明字段与 `proof` 为保留键，`voice` 原样存储）。`content.refs` 恰有一个音频 `data_obj`（`label = voice-YYYYMMDD-HHMMSS.<ext>`），
  `content.content` 为空。`waveform` 最多 `VOICE_WAVEFORM_SAMPLES = 64` 个 0–31 的整数，录音时每 50ms 取一次 RMS，按段取最大值并以全段峰值归一化，
  使接收方不下载音频就能画出波形。`messageVoice()` 宽松读取：edit 上的不算、时长非正数视为没有、越界电平钳位、缺波形画平线。
  其它客户端（OpenDAN、Telegram 隧道）只看到一个音频附件；Jarvis 的路由提示要求用 `llm_understand_media` 理解音频附件。
- 录音（`input/VoiceRecorder.tsx`）：输入框为空（无文字、无附件、不在编辑）时发送键换成麦克风。按住即录、松开发送；
  左滑超过 110px 丢弃，上滑超过 70px 锁定为免提录音（录音条左侧出现删除键，右侧按钮变为发送）；按下不足 350ms 即松开（单击）、
  回车 / 空格、或松开时麦克风授权仍未完成，都直接进入免提录音；Esc 丢弃。短于 0.5 秒的录音丢弃，最长 5 分钟（到时自动发送）。
  `MediaRecorder` 依次选择 `audio/webm;codecs=opus`、`audio/ogg;codecs=opus`、`audio/mp4`（Safari），码率 32 kbps；
  不支持 `MediaRecorder` / `getUserMedia` 或非安全上下文时不显示麦克风。授权被拒、无麦克风、启动失败在按钮上方给出提示。
  静音保护（DV 发现：macOS Chrome 发出的语音整段都是 0 采样，麦克风没有声音进来）：电平计在 AudioContext 处于 running 时
  记录峰值，连续 1.5 秒峰值低于半个 16-bit 量化步（1/65536）或音轨 `muted`，录音条显示“听不到声音：<设备名>”；
  整段都是数字静音的录音不发送，提示检查静音、笔记本合盖或在网站设置里换麦克风。电平计没在工作时（AudioContext 未运行）不做判断。
  开始录音会暂停正在播放的语音。发送走 Composer 的同一发送队列（§4.2）：回复、Agent 提问的回答态都照常带 `relates_to`；
  发送失败时录音作为附件放回输入框（卡片显示“语音消息 · 时长”），单独再发仍是语音消息，与其它附件一起发则是普通音频文件。
- 播放（`media/VoiceNote.tsx`、`media/voicePlayer.ts`）：圆形播放键 + 波形（已播部分实色）+ 时间（播放中为当前位置）；
  点击 / 拖动波形跳转，波形是 `role=slider`（← → 5 秒、Home / End）；播放中可切换 1× / 1.5× / 2×。全页只有一个音频元素，
  开始一条会停掉另一条。时长以 `voice.duration_ms` 为准（MediaRecorder 产出的 WebM 常无时长元数据）。
  收到的语音在首次播放前显示圆点；倍速与“已播放”记录在本机 localStorage `buckyos.messagehub.voice.v1`（最多 500 条），不跨设备同步。
- 表情（`input/EmojiPanel.tsx`、`input/emoji.ts`）：输入框右侧笑脸按钮打开面板：最近使用（默认 16 个常用，记录在 localStorage
  `buckyos.messagehub.emoji.v1`，最多 24 个）+ 8 个分类，底部分类栏跳转并随滚动高亮，顶部按英文名搜索（CLDR 名称，词首匹配）。
  数据 `input/emojiData.ts` 由 Unicode emoji-test.txt 17.0 生成：fully-qualified、Emoji 14.0 及以前、不含肤色变体，共 1849 个，
  面板首次打开时按需加载。选中插入到光标处，面板保持打开、焦点留在输入框（触屏打开面板时收起键盘）；方向键在网格内移动，Esc 关闭。
- 未做：录音后试听再发送、肤色选择、中文关键词搜索、贴纸 / GIF、回应面板复用完整表情集、跨设备同步最近表情与已播放状态、
  自动连播下一条语音、Safari 播放 WebM/Opus 的兼容转码。

#### 3.5.8 群聊发送者头像与资料（2026-11-09）

- **头像**：群会话里，别人的每一段连续消息（`continuesMessageRun`：同一发送者、间隔小于 5 分钟）的第一条左侧显示发送者头像（32px），
  同一段后续消息保留同宽空位，气泡左缘对齐；自己的消息仍靠右、不带头像；私聊不显示。行由 `renderers.tsx` 的 `MessageRow` 统一包装，
  文本、表情、语音、附件、撤回占位、通知与群通知卡片都走它。
- **图片来源**（`HubAvatar.tsx` 的 `SenderAvatar`）：发送者是 owner 列表里的实体或 owner 自己时用 `store.avatarOf`；否则读对方 DID 文档
  （`useDidPresentation`）。没有图片时显示名称首字（Agent 显示 Agent 图标），底色由 DID 稳定哈希到一组主题色（`senderTone.ts`），
  同一个人在同一会话里颜色不变，没有头像图片的成员也能分辨。
- **注入方式**：渲染器不直接依赖 store，经 `ConversationMessageActions.senderAvatar(did, name)` 取头像节点、`openProfile(did, name)` 响应点击；
  `ConversationView` 只在群会话提供 `senderAvatar`。访客页（`guest/GuestRoute.tsx`）只有名称，提供首字头像、不提供资料入口。
- **点击头像**：桌面布局打开系统对话框 `sysdlg/entity_info`（`useSystemDialog().open(ENTITY_INFO_DIALOG_PATH, { did, name?, avatar?, kind?, canMessage })`，
  契约见 [`components/network/UI_DATAMODEL.md`](../../components/network/UI_DATAMODEL.md) §7）；触屏布局进入详情页（`detailsTarget = 'profile'`，
  `ProfileDetails` 内嵌同一个 `EntityInfo`，关闭回到会话）。面板显示头像、名称、DID（可复制）、类型与 Zone、关系徽标与可达性，
  提供「发消息」和 `RelationActions`（加好友 / 允许消息 / 屏蔽…）。「发消息」：不在列表里的 DID 先 `addPeer`，再按默认会话规则打开与对方的会话；
  观察模式与本人不提供。
- **其他头像入口**（2026-12-07）：群成员列表（`MemberAvatar`）和左侧实体列表的头像也是资料按钮（`ProfileAvatarButton`，`data-testid="avatar-profile"`，
  可用 Tab 聚焦、Enter / 空格打开），点击只打开该 DID 的资料（包括本人和非好友），不触发所在行的操作；实体列表点名称仍切换会话，
  系统通知与未分组项没有资料入口。本人的头像在群成员、发送者和资料里都用 MessageHub 标题栏的同一张图（`HubProfileContext.selfAvatar`）。

#### 3.5.9 自己名下 Agent 的会话：Agent 面板、前台消息状态与工作控制（2026-11-10）

适用范围：对方是**查看者自己名下的 Agent**、且查看的是自己的消息（`store.isOwnAgent(context, entityId)`：real 取 `agent.list` 得到的 `agentDids`，
观察模式和别人的 Agent 都为假）。其余会话的入口、详情栏和输入框不变。群和联系人的侧栏不在这一轮。

**数据来源**。面板和控制都直接调 Agent 自己的 OpenDAN 服务（`components/conversation/worklog/source.ts` 的 `agentServiceClient(agentDid)`，
用登录者自己的权限，只有 Agent 的 owner 调得通），封装在 `agentpanel/source.ts` 的 `AgentPanelSource`（mock：`mock/agentpanel.ts`，
测试经 `window.__messageHubMockAgent` 驱动）。类型和解析在 `agentpanel/model.ts`；解析失败、身份不符都当读取失败。

| 读取 | 方法 | UI 类型 |
|---|---|---|
| Agent 全局摘要 | `home.summary {}` | `AgentSummary`：`sessions {working, waiting, failed, interrupted, total}`、`memory {perceptions, pending, cognitions, last_consolidation_at_ms}`、`goals`、`skills`、`runtimes` |
| 本会话的 Agent 侧状态 | `ui.conversation {peer_did, session_id}`（`peer_did` 是 owner 的 DID，`session_id` 是 MessageHub 会话 id） | `UiConversation {current: UiSessionView \| null, generations[], route_key}`（`route_key` 取自 `current.route_key`，没有当前一代时为空，「当前会话」页签不可用）；`UiSessionView {session_id, run_state, paused: PauseSource \| null, needs_input, one_line_status, open_turn?, unfinished_works, prompt {frozen_at_ms, current, changed[]}, route_group?, route_fallbacks?: RouteFallbackNote[]}`（`route_group` 是这一代自己的 AICC 路由策略组，`route_fallbacks` 是 `{kind: coverage \| unavailable, usecase, model, replaced?}`，每个用途和模型一条） |
| 路由策略组 | AICC `routing.groups.list {}`（不经 Agent，viewer 自己的组） | `RouteGroup {group_id, name}`；面板「AI 路由策略组」用 `session.route_group {sid, route_group \| null}` 设到当前这一代 UI Session，它发起的工作沿父链沿用 |
| 未结束的后台工作 | `session.work_tree {sid, unfinished_only: true}`（`sid` 是当前这一代 UI Session） | `WorkTree {agent_did, session_id, complete, sessions: WorkNode[]}`；`WorkNode` 是 `WorkCard` 加 `children`，Todo 绑定的卡片同样带 `todos` / `children`；超过 4 层（`WORK_TREE_DEPTH`）的丢弃 |
| 近期产物 | `deliveries.recent {limit, before?, route_key?}` | `DeliveryPage {entries: Delivery[], next_before?}`；`before` / `next_before` 是索引里的行位置；`url` / `mime` / `size` 可能缺省，没有 `url` 的条目不能预览和下载 |

`PauseSource = 'user' | 'parent' | 'interrupted' | 'goal'`：用户暂停、随父会话暂停、宿主重启造成的异常中断、随 Goal 休眠暂停。
`WorkCard.paused` 只在 `state === 'paused'` 时有；卡片第二行按来源写（`localizeLine` 的第三个参数）。

**刷新**。面板关着什么都不读。打开后每块用 `agentpanel/hooks.ts` 的 `usePanelResource`：立即读一次；当前 Turn 的 TaskMgr 树提示到达后
去抖 1 秒再读；时间线新增消息时再读；数据还会变（有打开的 Turn、有未结束的工作、处于暂停）时每 15 秒兜底，否则停止。读失败：
从未成功过的那一块显示「暂不可用」，成功过的保留旧值并标 `stale`；其余各块不受影响。摘要只在打开时读一次。

**面板结构**（`agentpanel/AgentSessionPanel.tsx`，`data-testid="agent-panel"`）。上部是 Agent 全局：头像、名字、在线、可复制的 DID、
摘要数字、「打开 Agent 首页」（`openAgentHome`，独立 `/messagehub` 页没有桌面时不显示）、免打扰与置顶（实体级，见 §4.4）。
下部是当前会话：标题与描述、Agent 侧状态（`agentConversationState`：`interrupted / paused / answering / working / idle / fresh`）、
第几代对话（`generationNumber`）、子会话树、「开始新对话」、近期产物（默认收起）、高级信息（提示词版本，默认收起）、
会话详情（原 `SessionDetails` 的全部内容，`embedded`，默认收起）、资料与权限（原 `EntityDetails` 的内容，`embedded`，默认收起）。

**前台消息状态**（`components/conversation/input/foregroundState.ts`，纯函数）。`latestTurnAnchor(timeline, viewerDid)` 取时间线上最新一条
带 `agent_task` 的对方消息（不算关系消息、自己的消息、已撤回的占位）；`turnMode(task)` 由它的 TaskMgr task 得出：

| task | `ForegroundMode` | 输入框 |
|---|---|---|
| `Running` / `Accepted` | `running` | 不能发送 |
| `Paused`，`message` 以 `interrupted` 开头 | `interrupted` | 不能发送 |
| `Paused`，其它 | `paused` | 不能发送 |
| `Waiting`（等子任务、等外部、等回答）、`Terminal`、`Promised`、读不到 | `idle` | 可发送 |

回答态优先：时间线说正在回答 Agent 的提问时（§3.5.5），照常能答。占位出现之前不禁用。禁用的是**发送**：草稿照常可编辑，
已提交未发出的保持排队（`ConversationComposer` 的 `sendBlocked`）。输入框上方的一行（`composer-blocked`）写明原因并带下面的控制按钮。
「开始新对话」调用期间同样禁用（`sendBlockedReason`）。

**前台 Turn 的控制**（`components/conversation/tasks/TurnControls.tsx`，只出现在输入框上方的 `composer-blocked` 一行，针对前台那条占位；
占位消息的任务区和工作卡片区不带这组按钮（v0.19 起，按钮挤在气泡里难看，输入框上的一组就够）；只对 Agent 的 owner，
由 `ConversationMessageActions.agentTurn` 开启）。Session id 与 Agent DID 取自 Turn task 的 input（`taskWorklogTarget`）。

| 状态 | 按钮 | 调用 |
|---|---|---|
| `running` | 停止 | `session.stop {sid, scope: 'turn'}` |
| `running` | 停止并撤回（先确认） | 对这个 Turn 处理的那条用户消息发 redact 关系消息（`sendRelation`）；Agent 的桥把 owner 的 redact 转成撤回并关掉 Turn，UI 不另调 kRPC |
| `interrupted` / `paused` | 恢复、停止 | `session.resume {sid}` / `session.stop {sid, scope: 'turn'}` |

没有「暂停」。点击后到 task 的 `revision` 变化之前显示「停止中…」「恢复中…」。回答态的 Stop 按钮对自己名下的 Agent 也调
`session.stop {scope: 'turn'}`，不再发 `/stop` 文本（别人的 Agent 仍发文本）。被撤回的输入：`turnInputMessage` 先按 task input 的
`input_keys`（消息 ObjId 列表，后端提供时）取，否则取占位之前查看者最新的一条消息；Turn 已结束的占位没有撤回入口，
消息菜单里原有的「撤回 / 删除」不变，只改时间线。

停止和撤回都不撤销 Agent 已经做的事，也不停这条消息已经发起的后台工作：确认框写明边界和还有几个后台任务不会跟着停；
Turn 被停止（task `Canceled`）后，卡片区顶部写「这条消息发起的 N 个后台任务还在运行」，每张未结束的卡片带「停止」
（`session.stop {sid, scope: 'session'}`，数据仍是 `session.work_cards`）。

任务区第一行的实时状态（`working (analyze_intent)`、`running shell` 等运行时固定英文）经 `localizeLine` 本地化；
`Paused` 且 message 以 `interrupted` 开头的 task 状态显示为「异常中断」。

**子会话树与节点控制**（`WorkSessionCards.tsx` 的 `WorkCardList` / `WorkCardRow`，气泡与面板共用）。顶层卡片的 TodoList 默认展开；
Todo 绑定的会话和更深的节点下面的内容默认收起（`work-branch-toggle`）。未结束的节点：暂停（`session.pause`，级联到它名下）、
已暂停的：恢复（`session.resume`）、任何未结束的：停止（先确认）；随 Goal 休眠暂停的节点没有恢复，提示去唤醒 Goal（`workControls`）。
树上有异常中断的节点时顶部给提示和「全部恢复」：`interruptedRoots` 找出中断节点里最靠上的，逐个 `session.resume`，其余靠级联。
停止后的节点不再出现在 `unfinished_only` 的树里，在树下留一行「已停止」和去 Agent 首页的链接（删除在那边做）。
点卡片打开该会话的整份工作日志（详情栏的 `worklog` 目标，返回回到面板）。

**开始新对话**。`ui.rotate {sid}`；有未结束的工作（`unfinished_works > 0`）或已经没有当前会话时按钮禁用并说明原因。
成功后 `current` 为空（状态 `fresh`），下一条消息由 Agent 新建一代。分隔标记：`generationBreaks(conversation)` 是各旧代的
`finished_at_ms`，由 `agentpanel/breaks.ts` 按 `(viewerDid, sessionId)` 记在 `localStorage`（`buckyos.messagehub.agentBreaks.v1`），
`useReaderWithBreaks` 在时间线对应位置插入一条本地状态行（`ui_item_kind: 'status'`）；早于已加载历史的不显示。
它只来自 `ui.conversation`，所以在这个浏览器打开过面板之后才有。头部 `⋮` 的「清空聊天记录」是另一件事（§4.5）。

**近期产物**。两个页签：当前会话（`route_key` 取自 `ui.conversation`）和全部；按时间倒序，滚到底取下一页（`before`）。
文件经它在 Agent `artifacts` 桶里的绑定读取（`Delivery.url`，`obj://bucket/...`）：预览用 `bucketObjectRef`，下载用 `bucketObjectUrl`，
走 owner 自己的桶权限，不经过 msg-center 的对象路由（那条路由要求消息上下文，别的会话的产物没有）。
「收藏」「定位到消息」只在已加载的时间线里找得到携带该对象的消息时可用（收藏仍走 `msg.collect_attachment`）；
「转发」按单个文件构造一条只带该 ref 的消息，复用 `store.forward` 与 `ForwardDialog`。

### 3.6 会话时间线投影模型

当前原型接口如下（`components/conversation/history/types.ts`）；真实接入需补 §6.6 的记录更新与分页能力：

```ts
export interface ConversationMessageReader {
  readonly readerKey: string
  readonly totalCount: number
  readRange(startIndex: number, count: number): Promise<readonly MessageObject[]>
}

export interface AppendableConversationMessageReader extends ConversationMessageReader {
  append(message: MessageObject): AppendableConversationMessageReader
}

export type ConversationListIndexEntry =
  | { kind: 'message'; key: string; messageIndex: number }
  | { kind: 'timestamp'; key: string; dateMs: number; anchorMessageIndex: number }
  | { kind: 'status'; key: string; status: ConversationStatusType; label: string
      anchorMessageIndex?: number; createdAtMs?: number }

export type ConversationListItem =
  | { kind: 'message'; key: string; index: number; messageIndex: number; data: MessageObject }
  | { kind: 'timestamp'; key: string; index: number; date: Date }
  | { kind: 'status'; key: string; index: number; status: ConversationStatusType
      label: string; createdAtMs?: number }

export interface ConversationProjection {
  readonly showActions: boolean
  readonly readerKey: string
  readonly messageCount: number
  readonly tailStatusCount: number
  readonly statusItemsSignature: string
  readonly lastMessage?: MessageObject
  readonly totalCount: number
  readonly entries: readonly ConversationListIndexEntry[]
}

export interface ConversationMaterializedWindow {
  startIndex: number
  endIndex: number
  items: readonly ConversationListItem[]
}
```

关键点：**index 空间是「投影后条目」而非「消息」**。时间分隔符与状态 pill 都占据 index 位，
所以 `ConversationListItem.index` 与 `messageIndex` 必须分开保存——虚拟滚动定位用前者，读消息用后者。

Reader 的三种实现：

| 实现 | readerKey | 用途 |
|---|---|---|
| `InMemoryConversationMessageReader` | `memory:{viewerDid}:{ownerDid}:{sessionId}` | mock 数据、本地追加 |
| `IndexedDbConversationMessageReader` | `indexeddb:{db}:{ns}:{viewerDid}:{ownerDid}:{sessionId}` | 大历史本地缓存 |
| `SessionApiConversationMessageReader` | `msg-center:{viewerDid}:{ownerDid}:{sessionId}` | `msg.list_session` 真实数据 |

表中是目标 key。当前 mock store 的 reader 已按 viewer / owner / Session 隔离，
旧 `SessionApiConversationMessageReader` 仍仅使用 `msg-center:{sessionId}`。各部分需无歧义编码，不能直接按 DID 中的冒号切分。

当前原型以 `readerKey` 变化触发重建、`totalCount` 增长触发追加。真实接入还必须通知同数量记录的状态更新、
删除和重新归类；仅有 append / totalCount 不能覆盖这些变化，扩展要求见 §6.6。

### 3.7 Self-host Group v2（2026-10-01 接入）

依据 `design/message_hub/Self-Host-Groupv2.md`、`src/frame/msg_center/doc/group-v2-backend.md` 与 2026-10-01 的「取消成员 proof」契约（`notepads/done/messagehub-group-v2-todo.md` §2.2）。
纯规则在 `groupModel.ts`（邀请链接、成员排序）、`components/conversation/model/groupNotice.ts`（通知解析、错误码、编辑窗口）和 `components/conversation/history/relations.ts`（消息关系折叠）；
store 接口为 `group / groupStatus / ensureGroup / groupSession / createGroup / updateGroupProfile / groupForInvite / inviteGroupMembers / removeGroupMember / approveGroupMember / rejectGroupMember / updateGroupMemberRole / moderateGroupMember / transferGroupOwner / cancelGroupOwnerTransfer / acceptGroupOwnerTransfer / createGroupInviteLink / revokeGroupInviteLink / requestGroupJoin / leaveGroup / deleteGroup / groupInvitation / acceptGroupInvitation / manageGroupSession / groupSessionMembers / ensureGroupSessionMembers / addGroupSessionMembers / removeGroupSessionMember / leaveGroupSession / inviteGroupSessionGuest / acceptGroupSessionInvitation / readReceipt`。

**信任与同意**：入群不需要成员签名的 proof，只看群一方（Owner / Admin 的邀请、邀请链接、`join_policy`）和成员一方（本人在卡片上接受；好友邀请由 msg-center 自动接受；Agent 只自动接受其 owner 的邀请，其他人的邀请由 owner 代为接受）是否同意。Agent 只能加入 owner 也在的群：host 以 `agent_owner_not_member` 拒绝时，建群、邀请失败列表、邀请卡片和群面板都显示 `messagehub.groupError.agent-owner-not-member`（`groupFailureText`）；选人器的候选不带 Agent 的 owner，不预先置灰。owner 退群或被移除时其 Agent 一起离开，时间线显示 `entity.member_left_with_owner`。请求认证只用登录 token。

- **群目录**：self 视角加载 `group.list_by_member`（`items` 为本 Zone 托管，`joined` 为远端托管且未停止的群），`GroupDoc.profile.name` 作为群名。Agent 观察不加载，也不做任何群写入。
- **会话键**：host 为本地成员写入登记行（`registered`、`origin = 'group'`、`peer_did = group DID`），`session_id` 是规范 MailboxAddress：默认 Session 为裸群 DID，具名 Session 为 `<group_did>/<编码后的 session_id>`。`groupSessionKey / groupSessionId` 负责互转。
- **发送**：`to = [group_did]`、`kind = 'group_msg'`，`to_session` 取解码后的原始 Session ID，默认 Session 不带；键无法解析的群会话只读（`binding_unknown`）。
- **默认会话**：群实体固定选择 id 为群 DID 的会话，缺失时不自动创建；在群实体上「新建会话」调用 `group.create_session`（具名 Group Session，成员默认继承）。
- **发言能力**：托管群按会话调用 `group.check_access(session.post)` 并缓存，从未得到结果时只读（`permission_pending`）；远端托管群由 host 在提交时判定；不在群目录或已解散为 `group_not_member`，已归档为 `group_archived`，规则不允许为 `group_post_denied`。打开群面板、群操作后，以及摘要刷新发现该群会话有新投影（host 对群投影发常规 `box_changed`，含移出成员时投影给本人的事件）时失效重查；重查期间沿用上次结果，输入框不切换成只读，重查遇到网络错误也保留上次结果。
- **本人消息**：host 不再把本人的群消息投影到本人 INBOX（只有 SENT 记录），时间线直接显示 `msg.list_session` 的结果，没有去重兜底。
- **群资料 `GroupInfo`**：`group.get_doc` + `group.get_config`（`revision`、`profile`、默认 Session 规则：`receipts`、编辑 / 撤回窗口）+ `group.list_members`（不可见时 `members = null`；含 `invited_by`，结果另带 `pending_owner_transfer`，仅成员可见）+ `group.list_sessions`（`GroupSessionInfo`：共享标题 / 说明 / 公告及其 revision、`lifecycle`、记录 `revision`、`has_guests`、`receipts`）+ `group.check_access`（`GroupCapabilities`：`group.invite_member` / `group.remove_member` / `group.approve_member` / `group.update_role` / `group.moderate` / `group.update_config` / `session.create` / `session.manage` / `session.invite_guest` / `session.update_shared_state` / `message.redact_any` / `session.mention_all`；`transferOwner` 为 `doc.controller === 本人`）。远端托管群经本 Zone 的 joined 绑定，并行读取 host 的成员列表（`group.list_members`）和邀请权限（`group.check_access` 的 `action` 为 `group.invite_member`）。`myRole` 来自本人处于 `active` 的成员记录，`can.invite` 只取宿主返回的 `allowed === true`。成员列表不可见时仍按宿主授权决定能否发起邀请。远端群面板只开放直接邀请，创建邀请链接、撤销邀请、退出群等操作仍限本地托管群。群的 Action Log 事件（`buckyos.action_log`：成员加入 / 退出 / 移出、角色、规则、Session 变化）出现在摘要的最新记录或当前会话新读到的尾部时，已加载的群资料重新加载（同一群合并为一次，加载中再来的请求在其后补一次），Session 参与者随之刷新，@ 候选因此跟上新成员。
- **群资料编辑**：Owner / Admin 在群面板修改群名与简介：`group.apply_config { expected_revision, idempotency_key, patch: { profile: { name, description } } }`，`expected_revision` 取 `GroupInfo.revision`。
- **成员管理**（群面板成员行菜单）：批准 / 拒绝（`group.approve_member` / `group.reject_member`）、设为 / 取消管理员（`group.update_member_role`，不需要本人同意）、转让群主（`group.transfer_owner` 发起，目标成员在 `owner_transfer` 卡片上 `group.accept_owner_transfer`；群主可 `group.cancel_owner_transfer`）、禁言 1 小时 / 解除 / 封禁（`group.moderate { muted_until_ms | blocked }`）。
- **邀请链接**：`group.create_invite_link` 返回 token（store `createGroupInviteLink` 直接返回 token），UI 展示为 `<group_did>?invite=<token>`（`formatInviteLink`），撤销用同一 token 调 `group.revoke_invite_link`。
- **加入群**：实体列表标题栏「+」菜单的「加入群」打开公共 `JoinGroupDialog`（`components/network/`）：输入群 DID 或邀请链接，`contact.lookup` 解析并预览（`group.get_doc`），`group.request_join { group_did, invite? }`，结果为 `active` / `pending_admin_approval` / `invite-required`；他 Zone 的群提示暂不支持。成功后 `ensureOwner(refresh)` 并打开该群。
- **Session 参与者**（会话详情「成员」一节）：`group.list_session_members { group_did, session_id? }` → `GroupSessionParticipants { items: [{ did, kind: group_member | guest, role?, state: included | invited }], complete }`，按会话 key 缓存（`ensureGroupSessionMembers`），群资料重新加载时一并刷新。读者能看到群成员列表时 `complete = true`、列出全部有效参与者；Guest 或成员列表对其隐藏时只列显式参与者与在该 Session 发过言的人（v2 §3.3），界面注明。待接受的 Guest 邀请只对有 `session.invite_guest` 的人列出（「已邀请，尚未加入」）。具名 Session 中，移出按钮（`group.remove_session_member`，确认后执行）对群成员要求 `session.manage`、对 Guest 要求 `session.invite_guest`，不对群主与本人显示；默认 Session 的成员在群面板管理。远端托管群同样调用 `group.list_session_members`，由成员 Zone 转发到 host 的 `GET <group_did>[/sessions/<sid>]/participants`，没有移出按钮；尚未加载或 host 拒绝时显示本地 `session.members`。
- **具名 Session 管理**（会话详情「群会话」一节）：归档 / 删除（`group.archive_session` / `group.delete_session`，带记录 `expected_revision`）、添加成员（`group.update_session { add_members }`）、邀请外部成员（`group.invite_session_guest`，对方在 `session_invite` 卡片上 `group.accept_session_invitation`，不需要 proof）、移出 / 退出（`group.remove_session_member` / `group.leave_session`）。`has_guests` 的 Session 在 Session 列表和详情显示「含外部成员」。
- **共享状态与昵称**：群会话详情的共享标题 / 说明 / 公告走 `group.get_shared_state` + `group.update_shared_state { session_id?, expected_revision, set, unset, idempotency_key }`，昵称走 `group.get_member_state` + `group.update_member_state`；非群会话仍显示「尚未启用」。
- **已读回执**：Session 规则 `receipts !== 'hidden'` 时，对本人最新一条群消息查 `group.list_messages` 得到 `session_seq`，再 `group.get_read_markers { session_id?, session_seq }` 显示「N 人已读」（`readers` 规则下附读者名）；标记已读时若已知 seq 则顺带 `group.update_read_marker`（host 也会按 READ 状态推进）。
- **入口**：实体列表标题栏「+」菜单的「新建群聊」、Groups 过滤器首行、空会话页、个人 / Agent 详情「和 X 建群」（预选该联系人）。选人一律用公共 `PeoplePicker`：建群对话框内嵌（`embedded`，`filter: { kinds: GROUP_MEMBER_KINDS = ['user', 'agent'], excludeBlocked: true }`，上限 `GROUP_MEMBER_LIMIT`），邀请成员与 Guest 用对话框（已在群里的人以 `exclude` 列出并注明状态），具名 Session 加成员用 `candidates` 限定为群的 active 成员。候选来自 msg-center（`contact.lookup`：本人联系人与本 Zone 用户，可输入新 DID 并保存为联系人）。创建调用 `group.create({ profile: { name }, invitations, group_id? })`；名称留空时用所选成员名生成。「短 DID」输入框默认取群名生成的建议值（`suggestGroupId`：转小写，连续的非 `[a-z0-9]` 变成 `-`），手工改过后不再随群名变化；边输入边用 `group.check_id` 预览完整 DID 并检查是否被占用，不合法或被占用时提示并禁用提交，清空则由 Zone 自动分配。入群方式默认「仅管理员邀请」；选「凭口令加入」时带 `configuration.membership.join_policy = 'passphrase'` 和 `join_passphrase { passphrase, expires_at_ms? }`，到期时间可选。邀请失败的人与原因在关闭选人对话框后单独列出。
- **邀请与通知**：通知为 `kind = 'operation'`、`machine.intent = 'buckyos.group_invitation'`，`machine.data = { group_did, action, by?, data }`，群名取 `group.get_doc`。`invite`、`session_invite` 是邀请人发给还不在群里的人，投递到与邀请人的会话（`dm:<inviter>`）。其他通知的来源是群：`from` 是群 DID，记录带 `group:<group_did>` tag，进群的默认 Session，操作者在 `by`，卡片的 X 取 `by`。各 action 的卡片：

  | action | data | 卡片 |
  |---|---|---|
  | `invite` | `{ invite_id, role, expires_at_ms, state, member_did? }` | `state = active`（好友邀请已自动接受，或本人已在群目录）显示「已加入」+「打开」，无「接受」；`pending_admin_approval` 显示「已接受，等待审批」；`invited` 显示「加入群聊」→ `group.accept_invitation { group_did, invitation_id }`；过期显示「已失效」。带 `member_did`（邀请的是本人的 Agent）时显示「X 邀请你的 Agent Y 加入」，接受时附 `member_did` |
  | `pending_approval` | `{ member_did, invited_by? }` | 「X 申请加入」+「批准 / 拒绝」→ `group.approve_member` / `group.reject_member` |
  | `owner_transfer` | `{ transfer_id, expires_at_ms }` | 「X 想把群主转让给你」+「接受群主转让」→ `group.accept_owner_transfer { group_did, transfer_id }` |
  | `session_invite` | `{ session_id, title?, profile? }` | 「X 邀请你加入会话」+「接受」→ `group.accept_session_invitation { group_did, session_id }`，成功后可打开 |
  | `rejected` / `removed` / `session_removed` | 不变 | 只显示文案 |

- **无法验证的消息**：他 Zone 托管的群，`group.list_by_member.joined[].unverified` 是本 Zone 验签确定失败、已跳过的消息，不进会话。群信息面板在成员列表下显示“本群包含无法验证的消息”和条数，开关打开后按新到旧列出自称的发送者、时间、正文和原因（`messagehub.group.unverified.reason.*`），未验证。
- **跨 Zone 申请入群**：`group.request_join` 返回 `active` 且 `sync_pending = true` 时报 `group-join-sync-pending`（已加入、仍在同步），不报加入成功。
- **跨 Zone 接受邀请**：仍调用本 Zone 的 `group.accept_invitation`，由服务端解析群宿主并验证、转发邀请确认。卡片采用返回成员的 `state`：`pending_admin_approval` 显示等待审批；`active` 在本地群目录和会话刷新完成后显示已加入。`sync_pending = true` 表示宿主已接受但本 Zone 尚未完成同步，显示等待同步和重试，不显示打开；刷新失败单独提示 `group-refresh-pending`。重试沿用同一 `group_did / invitation_id / member_did`；后台同步完成后，本人的群目录与会话刷新会自动把卡片更新为已加入。`group.list_by_member.invitations` 恢复等待审批状态，刷新页面不会退回待接受。远端不可达、身份验证失败、邀请过期或撤销分别显示对应原因。

- **管理**：群面板列出成员、角色和待加入状态；邀请、移出或撤销邀请（`group.remove_member`）、退出（`group.leave`）、解散（`group.delete`，仅群主）均先确认，失败显示 host 的原因码对应文案（`knownGroupErrors`：`invitation-mismatch`、`transfer-mismatch`、`agent-owner-required`、`invite-required`、`join-not-allowed`、`member-not-pending`、`revision-conflict` 等；未知码原样显示）。
- **消息关系与提及**（MsgObject v2 `relates_to` / `mentions`，`protocol/msgobj.ts`）：时间线读取时用 `foldMessageRelations` 折叠：`edit` / `redact` / `reaction` 消息不单独成行，目标消息带 `ui_relations`（最新一次同作者编辑的**完整 `MsgContent`**（`edited.content`，含 format / refs / machine；`edited.edits` 保留全部编辑记录，见 §3.5.4）+ 「已编辑」标记、撤回占位「消息已撤回」/「已被 X 删除」、按 key 汇总的回应计数 `reactions[{ key, dids, messages: { did → 回应消息 ObjId } }]`；目标为回应消息的 `redact` 是取消回应，从计数中移除该人，见 v2 §2.6「取消回应就是撤回这条回应消息」），`thread` 消息正常成行并引用目标（Agent Turn 的问答折叠在锚点下，见 §3.5.5）。发送侧全部是普通 `msg.post_send`（群会话 `group_msg`，直聊 `chat`）：回复（`thread`）和回应（`reaction` + `key`）在任何本人可写的会话都可用，编辑本人消息（`edit`，受 `edit_window_ms`）、撤回本人消息（`redact`，受 `recall_window_ms`）、管理员删帖（`redact`，需 `message.redact_any`）仅群会话。回应入口（buckyos#638，参考飞书 / Discord）：指针设备上气泡顶部悬停栏（`.mh-hover-bar`，`@media (hover: hover)`）给出 4 个快捷表情、「添加回应」表情面板（`REACTION_PALETTE`）和「…」菜单；触屏设备用页脚「…」菜单（含快捷表情与表情面板）。回应 chip 高亮本人已回应项（`aria-pressed`），点击切换：未回应则发 `reaction`，已回应则 `unreact` = 对 `ownReactionId` 的回应消息发 `redact`；同一 `(from, target, key)` 重复发送是 no-op。回应 / 撤回不计入会话活动预览（`isMessageActivity`）。Composer 的 @ 提及（`input/mentions.ts`）：光标前的 `@词`（`@` 位于开头或空白 / 左括号之后，`mail@host` 不算）弹出候选，候选为当前 Session 的参与者（`groupSessionMembers` 中 `included` 者，含 Guest，未知时用群成员），按名字前缀 / 词首 / 包含排序，最多 8 个，`session.mention_all` 能力下 `@all` 在匹配时排第一；↑↓ 选择，Enter / Tab 选中（替换整个 `@词` 并补一个空格），Esc 关闭（直到光标离开该 `@`）。@ 按钮在光标处插入 `@` 并打开同一列表。选中的人写入结构化 `mentions.dids`（只计仍出现在文本中的名字）；被提及的消息带「提到你」标记。两种 store 都不新增 RPC。
- **Session 详情**：群会话提示「群主可以查看本群的所有会话」（v2 §2.3.4）。

已知缺口：

1. 远端托管群目前只查询直接邀请权限。其他群管理能力及 `@all` 仍限本地托管群。
2. 真实后端的已读回执只覆盖本人最新一条消息；`group.list_messages` 最多向前翻 8 页（2048 条）找序号。

---

## 4. 输入模型与校验

展示模型与输入模型分离。以下四处是已有输入契约，以 Zod schema 作为校验事实来源，
`react-hook-form` 的字段类型从 schema 推导。新增创建与策略输入按 §3.3.3 的规则校验，
具体请求 schema 随 §9.3 的后端契约一起落地。

### 4.1 实体列表查询

```ts
export const entityFilterSchema = z.enum([
  'all', 'unread', 'pinned', 'people', 'agents', 'groups',
])

export const entityListQuerySchema = z.object({
  filter: entityFilterSchema.default('all'),
  /** 搜索词。空串表示不过滤；trim 后长度上限 64。 */
  searchQuery: z.string().trim().max(64).default(''),
})

export type EntityFilter = z.infer<typeof entityFilterSchema>
export type EntityListQuery = z.infer<typeof entityListQuerySchema>
```

实体列表的输入 `Entity[]` 已经不含 owner 本人、当前登录账号和 zone 的 `root`
账号（buckyos#638；`api/projection.ts` 的 `isHiddenAccount`：owner DID、登录用户 DID，
以及 `did:bns:` / `did:web:` 首段或 `zone_user` 联系人名字等于 `root` / 登录用户名者；
mock store 同规则）。这些账号的会话仍可经 `entityById` / launch context 打开，只是不在列表里。

匹配语义（`EntityList.tsx` 已实现）：

- `filter` 判定：`all` 恒真；`unread` → `unreadCount > 0`；`pinned` → `isPinned`；
  `people` / `agents` / `groups` → `type` 相等。
- `searchQuery` 判定：大小写不敏感，匹配 `name` 或 `lastMessage.text`。
- 二者是 **与** 关系。
- 过滤只作用于顶层实体，子实体不参与顶层过滤（避免父项被过滤掉后子项悬空）。

#### 4.1.1 标题栏与编辑模式

标题栏（`EntityListHeader.tsx`）从左到右：编辑 / 身份区 / `+` / `⋮`。

- **身份区**：自己的头像与昵称（`useCurrentUser`，取不到时退回 `avatarOf(ownerDid)` 与 DID 显示名）；
  观察模式显示被观察 owner（viewer 自己实体列表里的名字与头像）。昵称过长时截断为省略号，`title` 保留全名。
  昵称后的徽标为未读总数：未静音的顶层实体 `unreadCount` 之和。
- **同步状态**：不在线时身份区的昵称与徽标换成状态（转圈 + 文字，`role="status"` 播报）：
  Zone 连不上（`src/api/zone_link.ts`：kevent 断开后 5 秒内没有任何回应，不看 `navigator.onLine`）→ “Zone 连不上”；
  `store.syncStatus(context) === 'connecting'` → “连接中…”。
  真实 store 在会话列表刷新（`refreshSummaries`）失败后置为 `connecting`，下一次成功刷新恢复 `online`；
  Zone 恢复连接（`onZoneRecovered`，也含浏览器 `online` 事件）会立刻补一次刷新。mock 用 `configure({ sync })` 切换，
  Zone 连不上用 `window.__mockZoneLink.setDown`。
- **`+`**：发起聊天（§4.1.2）、新建群聊、加入群；观察模式（`canManage` 为假）整组禁用。
- **`⋮`**：返回桌面（仅独立路由）、媒体设置、收起列表（仅桌面布局）。
- **编辑模式**：编辑按钮切换（再次点击或 Esc 退出），行首出现选择圈，点行即选择，顶部显示已选数量，
  底部操作条为 置顶 / 静音（所选全部已置顶 / 已静音时变为取消）。没有任何 Session 的实体不可选。
  写入的是 Session 个人偏好（§4.4 `ui.pinned` / `ui.muted`）：置顶只写实体的默认会话（实体在任一会话置顶时即置顶，
  这样不打乱其它会话的排序）；取消置顶、静音、取消静音写该实体的全部会话（实体在全部会话静音时才算静音）。
  观察模式不提供编辑。没有后端接口按会话批量标记已读，因此暂无“标为已读”。

#### 4.1.1a 手机：系统标题行（2026-11-29）

手机（壳的 `useFormFactor() === 'mobile'`，独立页取启动时的判定）上没有 `EntityListHeader` 和筛选条，
内容交给宿主画的那一条全面屏标题行（`proposals/mobile-app-frame/TODO.md` T4.2，接口见 Desktop README“手机上的标题行与底部 Tab”）：

- 列表页：标题“消息”（筛选不是“全部”时换成筛选名），副标题为未读总数（同步状态不在线时换成状态）；搜索 → 标题行 `search`；
  筛选（一次一个）→ 标题的下拉菜单 `title_menu`（没有第二行）；编辑、发起聊天、新建群聊、加入群、全部标为已读、媒体设置 → 窗口菜单（`useWindowMenu`，
  不可用的项不列出）。编辑模式标题为“选择会话 / 已选 N 个”，Back 退出；进入子实体时标题为该实体，Back 回上一层。
  列表的滚动容器登记为主滚动容器（`useAppScrollContainer`），首行让出 `--buckyos-inset-top`，内容可滚到标题行下面。
- 会话页：Back（先关 Session 侧栏）、列表按钮开关 Session 侧栏、标题为对方名称、副标题为会话标题（静音时加“已静音”）；
  窗口菜单为 实体详情 / Agent 面板、编辑信息、静音、清空聊天记录。通知会话的筛选 → 标题的下拉菜单
  `title_menu`，筛选不是“全部”时副标题前加筛选名。
  历史与搜索在共享的 `ConversationSurface` 里，它没有顶部留白的入口：会话页整体从标题行下方开始，
  并把不滚动的页面根元素登记为主滚动容器（第二行不随历史滚动收起）；搜索仍是会话里的浮动搜索按钮与搜索条，
  刷新中显示一枚浮动状态。底部（输入框下）留出 `--buckyos-inset-bottom`，浏览器独立页再加 safe-area。
- 详情页、Session 侧栏从标题行下方开始，详情页暂时保留各自的标题条（关闭按钮与标题行的 Back 等价）。
- 发起聊天、新建群聊、加入群、新建会话、处理会话、转发、邀请链接以二级页打开（窗口对话框 `presentation: 'page'`）：标题行是对话框标题和 Back，
  列表页的搜索、筛选和“更多”菜单在此期间不显示，客户端的底部 Tab 让开；Back 等于表单的取消。确认框仍是卡片，打开期间标题行同样只留标题和 Back。

#### 4.1.2 发起聊天与新建会话（2026-11-09）

两个入口，职责分开：

| 入口 | 位置 | 对话框 | 结果 |
|---|---|---|---|
| 发起聊天 | 实体列表标题栏 `+` 菜单、空会话页 | `NewChatForm`：只有一个搜索框和实体列表 | 进入所选实体**最近一次活动**的会话 |
| 新建会话 | Session 侧栏顶部（会话头不再有新建按钮） | `CreateSessionForm`：会话名称、可选描述、连接 | 在当前实体下登记一个新会话 |

**发起聊天**（`NewChatDialog.tsx`）：

- 打开即聚焦搜索框。候选 = owner 的实体（含子实体，`entitySearch.ts` 的 `rankEntities`）+ `contact.lookup`（`kinds: ['user', 'agent']`，
  去掉已在列表中的、本人和不可达的；空输入时即本 Zone 用户）。lookup 只显示对应当前输入的结果。
- 模糊匹配：名称按「整串 > 前缀 > 子串（越靠前越好，词首加分）> 字母按序出现在一小段内」打分，DID 只做子串匹配；
  多个词都要命中；同分保持列表原顺序（置顶、最近活动）。不做拼音匹配。
- 每行：头像 + 两行（名称；类型 · 状态 / Zone · DID，未在列表中的注明「尚无会话」）。始终有一项被选中（默认第一项），
  ↑/↓ 移动，Enter 或「进入」确认，双击某行直接进入；输入变化后选中项回到第一项。
- 进入：不在列表中的先 `addPeer`；取该实体 active 会话中 `lastActiveAt` 最大的一个（`latestActiveSession`），没有会话时走默认会话规则
  （`ensureDefaultSession`，按需创建 native 会话）。这与点击实体行不同：实体行打开默认会话（群为主会话，Agent 见 §3.3.7）。
- 与个人首次发起原生私聊时，自动登记 `dm:<对方 DID>`。发送时省略 `to_session`，双方各自的默认私聊同时承载普通消息和好友申请。已归档的默认私聊保持归档，手动新建的会话使用独立 ID。

**新建会话**（`SessionDialogs.tsx`）：

```ts
export const newSessionFormSchema = z.object({
  title: z.string().trim().min(1).max(64),      // 会话名称，必填
  description: z.string().trim().max(500),      // 可选
  connection: z.string().min(1),
  setDefault: z.boolean(),                      // 只有 Agent 有：创建后设为默认会话
  memoryMode: z.enum(['normal', 'no_write', 'no_read_write']), // 只有 Agent 有
})
```

- 实体就是打开 Session 侧栏的那个实体，对话框标题带实体名，不再选择实体。
- 连接默认选 native，显示名为 `NATIVE_CONNECTION_LABEL = 'Named Message Protocol'`（会话详情与侧栏的连接名同样使用它，不再显示 BuckyOS）；
  native 在该实体上不能创建时才默认到第一个可创建的连接。所选连接不可创建时显示原因并禁用「创建」。
- 描述：群会话随 `group.create_session { description }` 成为共享说明；其它会话后端没有共享状态，写入 owner 自己的 `ui.description`（§4.4）。
  显示取 `sessionDescription`：个人描述优先，其次共享说明；出现在会话详情标题下和 Session 侧栏标题下。
- 触屏布局创建成功后收起 Session 抽屉。默认会话（`ensureDefaultSession`）仍以空名称创建，不经过此对话框。

### 4.2 Composer 草稿

```ts
export const composerAttachmentSchema = z.object({
  id: z.string().min(1),
  file: z.instanceof(File),
  /** 目录拖拽 / 目录选择时的相对路径。 */
  relativePath: z.string().max(1024).optional(),
  directory: z.custom<AttachmentDirectory>().optional(),
  voice: z.custom<VoiceNote>().optional(),
  zoneKey: z.string().optional(),
})

export const composerDraftSchema = z.object({
  content: z.string().max(32_768).default(''),
  attachments: z.array(composerAttachmentSchema).max(64).default([]),
}).refine(
  (draft) => draft.content.trim().length > 0 || draft.attachments.length > 0,
  { message: 'messagehub.composer.emptyDraft' },
)

export type ComposerAttachmentItem = z.infer<typeof composerAttachmentSchema>
export type ComposerDraft = z.infer<typeof composerDraftSchema>
export type ConversationComposerSubmitPayload = ComposerDraft
```

约束说明：

- `content` 上限 32 KiB，超出时禁用发送并显示计数提示，不做静默截断。
- `attachments` 上限 64 项；附件按 `relativePath || file.name`、大小与 `lastModified` 去重，
  同名不同内容的文件都保留（iOS 相机每张都叫 `image.jpg`，粘贴的截图都叫 `image.png`）。
- 回形针打开系统文件选择框（`sysdlg/select`），可从 BuckyOS Files 多选文件，也可选择本机文件。旁边的文件夹按钮打开同一选择框的目录模式。Zone 项按来源地址去重。
- 草稿卡片使用 Files 的 `FileThumb` 显示缩略图或文件类型图标。点击卡片调用系统 Preview 查看待发送内容，目录内的文件按相对路径组成预览列表。关闭预览后可以继续编辑草稿，或通过卡片的移除按钮单独删除附件。
- 预览读取加入草稿时的文件快照。Zone 文件需要服务端转换时，Preview 使用已读取的不可变对象，或从草稿字节生成该对象。同一路径之后被替换，草稿仍显示原先选中的内容。本机文件使用系统 Preview 的本地预览能力。
- HEIC / HEIF 等浏览器不一定能显示的图片按原件上传，不在浏览器里转码。显示由 Preview 的转换管线负责（nfs_server `repr`，附件经 `msg.prepare_save_attachment` 交给查看者的会话后转换），下载得到的是原件。
- 每个叶文件上限 64 MiB，SDK 完成 FileObject / ChunkList / DirObject 登记且 `objectStatus === ready` 后才提交消息；msg-center 用 `NamedDataMgr::open_reader` 读取单 chunk 或 ChunkList，下载仍有 64 MiB 内存缓冲上限。
- 文件夹作为一个 DirObject 附件，保留选中根、嵌套和同名不同路径；目录内文件保持原始字节，不进行图片规范化。目录拖拽保留空目录，FileList picker 无法提供空目录节点。枚举失败显示具体路径和原因，整个选择失败，不把失败当目录结束。
- `importFiles` / `importDirectory` 接收已选对象，`ensureUploaded` 完成上传和登记；页面不覆盖全局 picker、不手工写对象。发送失败重用导入 session，发送成功释放客户端 session；取消中止当前导入并恢复草稿，移除附件释放本任务 session。
- 会话中每个文件夹附件显示为一行。点击目录后按附件预览偏好打开 Preview，使用与压缩包相同的目录列表，可以进入子目录、查看文件并逐级返回。接收端以附件根 ObjId 验证消息/群上下文权限，`inner_path` 只在该根之下解析。支持 File System Access 的浏览器可直接保存真实目录（含空目录），其他环境保留逐文件下载。消息保留继续按根递归 pin，检查完整依赖。
- 空草稿（无文本且无附件）不可提交，错误文案走 i18n key。
- 提交即快照（2026-09-30，E2E MH2U-1）：Enter / 发送把当前文本与附件快照放入 Composer 发送队列，
  立即清空输入并持久化空草稿，用户可继续输入；发送中不锁输入框。队列按提交顺序逐条调用 `store.send`，
  保证顺序；任一条失败即停止，把失败项与仍在排队的项按顺序放回输入框（位于当前输入之前）并提示，
  组件已卸载时写回持久草稿。草稿只由 Composer 写；`store.send` 成功后不得再清空持久草稿，否则会覆盖下一条。
  输入法组合中的 Enter 不提交。
- 语音与表情（2026-10-19，§3.5.7）：空输入框的发送键是麦克风，录音得到的单个附件带 `voice`（`ComposerAttachmentInput.voice`），
  提交时成为 `ConversationComposerSubmitPayload.voice` / `OutgoingPayload.voice`；表情面板把 emoji 插入光标处，与手输文字无区别。
- 提交即出气泡（2026-10-12）：每次提交带 `localId` 与 `submittedAt`（作为消息 `created_at_ms`，用于显示；msg-center 按到达时间给 SENT 记录 sort_key，见 Message Center.md §2.3），
  Composer 在队列变化时调用 `store.stageOutgoing(context, sessionId, queued)`，队列里尚未发出的每一项立即显示为待发气泡
  （`ui_message_id = pending:<localId>`、`ui_staged`、`ui_delivery_status: 'sending'`，附件消息 `ui_upload.phase = 'queued'`）；
  编辑 / 撤回 / 表情不显示待发气泡。`store.send` 开始后同一气泡转为发送中：附件消息先 `preparing`（HEIC 转换、计算对象 ID）
  再 `uploading`（`loaded / total` 字节），上传完成后由带真实 `obj_id` 的乐观项（§4.2.1）替换；上传失败则移除气泡，
  按上一条放回输入框。待发气泡的附件以页面内 `local:<uuid>` 对象 ID 引用本地文件，渲染与点开预览都走同一套附件组件。

#### 4.2.1 草稿 → MsgObject 的构造规则

**原型现状是把附件名拼成一行 mock 文本塞进 `content.content`，这不是目标模型。** 目标构造规则：

```ts
function buildOutgoingMessage(draft: ComposerDraft, ctx: OutgoingContext): MsgObject
```

| 草稿部分 | 目标位置 |
|---|---|
| `content`（trim 后） | `content.content`，`content.format = 'text/plain'` |
| 语音（只有一个附件且带 `voice`） | 附件照常上传进 `content.refs`，另写顶层 `voice: { duration_ms, waveform }`；待发气泡同样带 `voice`，上传期间即可播放本地文件。转发、重新发送保留 `voice` |
| 每个附件 | 先上传到 named_store 得到 `obj_id`，再追加一项 `content.refs[]`：`{ role: 'input', target: { type: 'data_obj', obj_id, uri_hint }, label: relativePath ?? file.name }`；上传完成后本地文件登记为该 `obj_id` 的内容，自己刚发的附件显示、预览、下载都不再从服务端回读 |
| 会话归属 | 原生具名会话使用 `to_session = session.id`（MsgObject v2）；默认会话（`dm:*`、与实体同 id 的会话）省略 `to_session`；`thread.topic` 不承载会话；目标连接 / 远端上下文映射见下 |
| 发送者 | 首期仅自己的可写 Session：`from = context.sessionOwnerDid = context.viewerDid`；Agent 观察模式禁止构造出站消息 |
| 目标 | `to` 使用当前 Session 的稳定 `binding.targetDid` / `binding.endpointDid`；群指向群 DID，不能自动选择联系人其它绑定 |
| 幂等 | `msg.post_send` 的 `idempotency_key`，由 `{ownerDid}:{sessionId}:{clientNonce}` 无歧义编码生成，重发不产生重复消息 |
| 去重 | 每条消息填随机 `nonce`（小于 2^53，保持 JS 安全整数），内容相同的两条消息不会合并为同一 ObjId |

上表会话归属仅适用于原生绑定：`to_session` 只能在 `to` 恰有一个 DID 时使用，取值不合法（1–200 字符、
无首尾空白与控制字符、不是 `.` / `..`）时本地拒绝发送；不能把展示标题写进 `thread.topic` 后声称它决定归属。
目标后端须将选中的本地 Session 与远端上下文稳定映射，
尤其 tunnel 回复不能把本地 Session ID 当成外部 thread ID；映射未明确时不开放发送（§9.3）。
提交前检查 `session.access.mode === 'read_write'`、当前身份与 Session owner 一致、绑定仍有效；
键盘快捷键、附件上传、失败重试与普通发送使用同一能力门禁。

发送后的乐观更新：立即用 `ui_delivery_status: 'sending'` 追加到 reader，
必须保留完整 `PostSendResult { ok, msg_id, deliveries, reason? }`。当前 `postSendMessage()` 返回 void 并忽略结果，
接入时须修正；RPC 正常返回仍可能是 `ok:false`，例如目标 tunnel 不存在或作者被拒绝。

- `ok:false`：显示提交失败与 reason，不伪造后端 SENT 记录；失败草稿 / 本地失败项可恢复。
- `ok:true`：只表示消息进入发送历史与投递队列。可显示“已提交”（现有 `sent` 提示），
  随后以 `SessionMessageItem.delivery` 更新发送中、部分失败、送达等状态。
- 保留 clientNonce、幂等键、原始 MsgObject、返回 msg_id 及 deliveries；用 owner + msg_id + 出站方向
  对账服务端记录，以 record_id 替换乐观项，避免提交回显产生双消息。实现：`ok:true` 后乐观项带
  `ui_sent_msg_id = msg_id` 继续显示“发送中”，任何一次时间线合并出现同 msg_id 的记录时才移除，
  中间不会出现气泡消失的空档。
- 提交超时 / 结果未知时保持原始对象和幂等键重试，不重建 created_at_ms / nonce。
  后端自动投递重试由 executor 管理；复用 post_send 的幂等键不会重新启动 DEAD 任务。
  按目标人工重投目前没有对应 UI RPC，协议补齐前不提供会造成整条消息重复投递的通用“重发”。
  例外（2026-09-30）：全部目标均 FAILED / DEAD（`delivery.overall = failed`，无任何成功或待投目标）时，
  气泡提供“重新发送”，以同样正文与附件 refs 作为一条新消息（新 created_at_ms 与幂等键）提交，
  不会向已收到的目标重复投递。失败说明主文案说明可采取的动作，逐目标状态与错误放在默认折叠的“技术详情”。
- 投递状态图标带可读文字（sending / sent / delivered / read / failed）；delivered 明确为“已送达对方收件箱，
  不代表已读”，不使用 live region 以免重复播报。
- `cyfs-cached` 只表示网关暂存、仍待接收确认；保留该状态提示，不标记 delivered/read。

#### 4.2.2 从其他 App 分享来的内容

客户端把用户在手机上分享的内容经 App Frame 交过来（`standalone/share.ts` 的 `useReceivedShare`，契约见
`design/sdk/context ext.md` §9.5）。打开选人对话框（`ReceivedShareForm`），选定后写进该实体可写默认会话的草稿：
文字和链接接在已有草稿后面另起一行，文件加进草稿附件，然后进入会话，由用户发送。

- 分享带结构化数据时也只发文字，例如地点发成名称、地址和链接三行。
- 该会话的下一条消息（普通、回复或 thread 内的消息，含附件上传）提交成功后报告 `done`；取消选人报告
  `canceled`；文件读不到时在表单里说明原因。
- 观察 Agent 会话时先退出观察模式。

#### 4.2.3 应用嵌入会话的发送回执

系统页按父页面的 origin 和当前用户可用的网页主机名确定 AppId。`msg.open_app_session` 按用户、应用、Agent 和 `conversation_key` 原子地创建或恢复会话。显式新建时不传业务键。按 `session_id` 恢复时同样由消息中心核对 `ui.source`。未指定新建或业务键时仍找最近的匹配会话，找不到时才在首次发送时创建。

`embed.request` 使用 `msg.send_app_request` 提交规范化后的文本、对象引用和请求号。受理后系统页从服务端重新读取消息。`embed.query` 先调用 `msg.get_app_request`，未命中时返回 `not_found`，不会发起推理。若已受理且目标为用户自己的 Agent，系统页用返回的消息 ID 向 Agent 查询 `ui.message_status`，只把这条请求的状态交给应用。Agent 暂不可用时仍可报告已受理。会话当前的前台 Turn 可能对应其他消息，不能用它推断某次请求的结果。

### 4.3 实体备注编辑（Panel C）

```ts
export const entityNotePatchSchema = z.object({
  note: z.string().trim().max(280).optional(),
  tags: z.array(z.string().trim().min(1).max(24)).max(16).default([]),
  accessLevel: z.enum(['block', 'stranger', 'temporary', 'allow']).optional(),
})

export type EntityNotePatch = z.infer<typeof entityNotePatchSchema>
```

映射到 `contact.update_contact` 的 `ContactPatch`。`domain === 'external'` 的实体只允许提交 `note` 与 `tags`；
`accessLevel` 字段在 external 实体的表单里不渲染。

### 4.4 会话本地状态（`ui_session` KV）

后端 KV 是无 schema 的 `{ session_id, key, value: Value }`，UI 侧必须自行约定并校验：

```ts
export const uiSessionStateSchema = z.object({
  /** 仅当前用户的个人显示标题覆盖。 */
  'ui.title': z.string().trim().min(1).max(64).optional(),
  /** 仅当前用户的会话描述（§4.1.2）；群会话的共享说明不在这里。 */
  'ui.description': z.string().trim().min(1).max(500).optional(),
  'ui.pinned': z.boolean().optional(),
  'ui.muted': z.boolean().optional(),
  /** 置顶消息快照（§3.3.6）；`null` 表示未置顶。 */
  'ui.pinned_message': pinnedMessageSchema.nullable().optional(),
  'ui.tags': z.array(z.string().trim().min(1).max(24)).max(16).optional(),
  /** 未发送草稿文本。附件不持久化。 */
  'ui.draft': z.string().max(32_768).optional(),
  /** 客户端已读水位（sort_key）。用于跨端对齐未读分割线。 */
  'ui.last_read_sort_key': z.number().int().nonnegative().optional(),
  /** 这个会话是哪个 App 新建的，值是 App 的 id：Agent 浏览器写 `agent-browser`（它的事情列表只列带这个标记的会话），内嵌会话页 `/embed/conversation` 由 `msg.open_app_session` 写嵌入方 App 的 id。来源标记的读取与缓存见 `components/conversation/agentSessions.ts`。 */
  'ui.source': z.string().trim().min(1).max(64).optional(),
})

export type UiSessionStateKey = keyof z.infer<typeof uiSessionStateSchema>
```

规则：

- 读取到无法通过 schema 的值时 **丢弃该 key 并按缺省渲染**，不阻塞整个会话加载。
- `ui.*` 前缀为 MessageHub 保留，其他消费方（Agent Runtime 等）不得写入。
- 修改个人显示标题 = 写 `ui.title`；清空 = 删除该 key，回落到 3.3.1 的派生标题，不发布 Action Log。
- 共享标题与成员昵称不能写入此 KV；它们使用 §3.3.5 的持久状态及授权修改契约。
- 当前 KV 只按 `session_id` 寻址，尚不满足多 owner 隔离。目标至少按 `(ownerDid, sessionId, key)`
  保存与授权；浏览器草稿 / 选择态 / 缓存另按 viewer 隔离。接口补齐前不能向其中写 Agent 的会话状态。
  （owner 维度已实现：`ui_session.*` 带 `owner` 时读写 `owner_ui_session_states`，个人偏好均走该路径。）
- 运行态（`typing` / `active` / `status_line`，2026-09-30，MH2U-5）：约定由 Agent 产生，以 Agent 自身 DID 为 owner
  写在 `(agentDid, agent 侧 sessionId, key)`。**后端没有写入方**（2026-11-10 核对：OpenDAN 不写这三个键，只有 mock 在填），
  真实环境里会话头和会话列表的运行状态行恒为空；Agent 在一个会话里做什么，以 Agent 面板和占位消息的任务区为准（§3.5.9），
  它们读的是 Agent 自己的 OpenDAN 服务和 TaskMgr，不依赖这三个键。UI 仍只对 Agent 会话轮询，读 `owner = agentDid`；
  原生 DM 的 agent 侧 session id 为 `dm:<viewerDid>`，具名（`to_session`）会话两侧同 id；观察模式直接读被观察 owner。
  人类之间的会话不轮询运行态；无 owner 的旧 `obj://msg-center/ui-state` 路径普通用户无权读取，UI 不再调用，
  若某会话读取被拒绝则本页不再重试。
- 实体级免打扰与置顶（2026-11-10）：没有单独的键。实体「静音」= 它的每个会话都 `ui.muted`，「置顶」= 任一会话 `ui.pinned`
  （`MessageHubView` 的 `updateEntityPreferences`）；`EntityDetails` 的两个按钮和 Agent 面板上部都接到它。
  实体整体处于静音时，`store.create` 新建的会话（含 `ensureDefaultSession` 建的默认会话）继承 `ui.muted = true`。
- `binding`、实体创建策略、授权能力不是此 KV 的展示键；tunnel 风险确认按 §3.3.4 仅保存在页面内存。

### 4.5 owner 本地 Session 生命周期（2026-09-07 已实现：`owner_sessions`）

沿用已落地 mock 的产品语义，生命周期独立于 `RecipientState`、共享标题及对端连接：

| 动作 | 目标效果 |
|---|---|
| 归档 | 移出活动列表，保留每条消息阅读状态、未读计数、历史与草稿 |
| 恢复 | 使用原 Session 引用、历史及活动时间，重新进入活动列表 |
| 彻底删除 | 移除当前 owner 的 Session 可见历史引用、草稿及相关个人偏好，不删除其它 owner 的引用或联系人 / 连接 |
| 清空聊天记录 | 只移除当前 owner 的可见历史：会话本身、登记、标题、置顶 / 静音等个人偏好和草稿都保留，其它参与者的记录不受影响 |
| 新消息 | 有效普通消息可以解除归档；删除水位后的有效新消息可按连接规则形成新可见历史，旧消息重放不能复活已删内容 |

当前 `msg.update_record_state` 只处理单条记录。`ARCHIVED` 仍进入 list_sessions/list_session，
改写后不再计为 UNREAD，也没有恢复到普通阅读状态的迁移；`DELETED` 仅在会话查询中被过滤。
因此批量写这些状态既不能保持归档语义，也不能兑现会话级删除承诺。

已实现：`msg.archive_session` / `msg.restore_session` / `msg.delete_session` / `msg.get_session_state` 以 `owner_sessions`
持久保存生命周期与删除水位 `(sort_key, record_id)`，`msg.list_sessions` / `msg.list_session` 与未读、请求计数均在水位之后统计；
新 `chat` / `group_msg` / `deliver` 记录提交后自动解除归档。手工创建走 `msg.create_session`（registered 行，空历史可列出）。
清空聊天记录（2026-11-09，`msg.clear_session`）：与删除共用可见性水位，但水位只推进到会话**现有最新记录**的 `(sort_key, record_id)`，
不抬到当前时间，因此清空后紧接着到达的消息不受发送方时钟影响都可见；重放的旧消息仍被隐藏。登记、生命周期、标题和 `ui_session` 状态不动。
已登记的会话清空后以空会话留在列表里；只凭记录存在的会话（未登记）清空后没有可见记录，要等下一条消息才重新出现，
所以 UI 的 `clearHistory` 对未登记会话先用其归属的 peer（native 的 `targetDid` / tunnel 的 `endpointDid`）与 origin（群为 `group`）调用
`msg.create_session { session_id }` 登记，再清空。成功后本地清空该会话的时间线并取消置顶消息；清空前发出、之后才返回的分页结果按水位过滤，不会把旧消息带回来。
入口在会话头 ⋮ 菜单，执行前确认；通知会话（`sysnotify:*`）与观察模式不提供。

后端需持久保存 owner 范围的生命周期、删除水位与最小连接来源，提供幂等的会话级操作及并发新消息处理。
删除的不可恢复范围是该 owner 的本地历史引用；不可变对象还可能被其它 mailbox/delivery 引用，
对象回收必须单独按共享引用处理，不能承诺清除所有物理副本。操作成功后再清理本地缓存，
失败不展示成功结果；能力未提供时禁用对应操作并说明原因。RPC 名称和存储方案在实现阶段定义。

### 4.6 消息请求与联系人关系

后端 `REQUEST_BOX` 承载低信任来源消息。UI 按记录的 `box_kind` 标识请求，不把整个 Entity / Session 永久标为陌生人；同一会话可能包含历史请求与普通消息。

关系的显示规则、可用动作与确认强度统一由 [`components/network/UI_DATAMODEL.md`](../../components/network/UI_DATAMODEL.md) §3 定义，MessageHub 不再自带准入逻辑（store 的 `admission` / `setAdmission` 已删除）：

- **请求横幅**（`RelationPanel.tsx` `RequestBanner`）：会话 `requestCount > 0`，且本人视角下对方既不是好友、也未被允许（`allow` 或有效 `temporary`）时显示。内容为请求数、`RelationBadge` 与 `RelationActions`（加好友 = `contact.send_friend_request`，允许消息 = 只改 `access_level: 'allow'`，屏蔽 = `contact.block_contact`，已屏蔽时为解除屏蔽，收到请求时为接受）。关系来自 network 缓存（`contact.list_contacts` + `contact.list_friend_requests`），动作完成后 `ensureOwner(refresh)`。已加载的界面保持挂载，刷新期间 owner 状态为 `ready` 并带 `refreshing: true`，会话标题栏与实体列表标题栏显示局部 loading；刷新完成后收起提示。首次加载仍显示 loading 页面。
- **实体详情「关系」**（`RelationSection`）：人和 Agent 显示完整的 `RelationBadge` 与 `RelationActions`（含解除好友、删除联系人），并可「在“我的网络”中打开」（`openMyNetwork({ entity })`）。群、服务、系统通知和 Agent 观察不显示。删除联系人的确认框有「同时删除与此联系人的会话」，默认不勾选：只删联系人时会话与历史保留；勾选时 `removeContact(did, { deleteSessions: true })` 在删除联系人后对本人与对方的每个非群会话（按投影归属，包括别名）调用 `msg.delete_session`，再由 `store.contactRemoved` 把该实体移出列表；正打开它时视图关闭。msg-center 在成为好友和删除联系人时把对方留在消息请求里的记录结清到 INBOX，删除后不会凭空出现请求或未读。
- **好友请求卡片**：`machine.intent = 'buckyos.friend'`、`data.action = 'request'` 的消息（`friendNotice.ts`）渲染为卡片，状态取 `contact.list_friend_requests` 中同 `request_id` 的记录（`pending` / `accepted` / `ignored` / `rejected` / `cancelled` / `expired`），本人收到的待处理请求可接受 / 忽略 / 屏蔽（屏蔽先 `ignore` 再 `block_contact`），本人发出的可撤回。accept / reject / cancel / remove 不留邮箱记录。

单独允许消息时，旧请求仍在 `REQUEST_BOX` 中。成为好友或删除联系人后，移入 `INBOX` 的记录有新的 `record_id`。同一会话的时间线按 `msg_id` 用收件记录替换对应的请求记录，即使旧分页稍后返回也只显示一次。请求计数归零时，刷新范围覆盖已加载的请求记录。群发言、成员管理等权限仍通过 GroupMgr 判断，不能从好友关系或 native 连接推导。

**新联系人与未知 DID**：store `addPeer(context, did, { name?, type? })` 把没有会话的 DID 列为实体（api：`OwnerData.peers` 进入投影，非 tunnel DID 视为 `managed`；mock：同样记在内存，有会话后从会话恢复）。launch / 路由带陌生 DID（例如 My Network 的「发消息」）时先 `addPeer` 再按默认会话规则创建 native 会话；「发起聊天」对话框（§4.1.2）里经 `contact.lookup` 找到的人、群聊里点头像后「发消息」的人，同样先 `addPeer` 再打开。

---

## 5. 状态模型

### 5.1 通用状态容器

```ts
export type LoadingState = 'idle' | 'loading' | 'success' | 'error'

export interface DataState<T> {
  status: LoadingState
  data: T | null
  error: string | null
  /** 分页加载中（首屏已出、正在追加）。与 status='loading' 区分。 */
  isLoadingMore?: boolean
  /** 是否还有下一页。 */
  hasMore?: boolean
}
```

### 5.2 各视图的五态

#### Panel A 实体列表 — `DataState<Entity[]>`

| 状态 | 触发 | 呈现 |
|---|---|---|
| 正常 | `status='success'` 且过滤结果非空 | 实体列表 |
| 空（无数据） | `status='success'` 且 `data.length === 0` | 按能力引导与 Agent 新建会话或建立连接；Agent 观察仅显示空态 |
| 空（过滤无结果） | 过滤后为空但 `data.length > 0` | `messagehub.noResults` + 清除过滤按钮 |
| 加载 | `status='loading'` | 8 条骨架行 |
| 错误 | `status='error'` | 错误文案 + 重试 |
| 进度 | `isLoadingMore` | 列表底部行内 spinner |

「空数据」与「过滤无结果」必须区分——原型当前只有后者。
未归类 Session 分组单独保留（§3.2.1）；有未归类历史时不能显示“没有任何会话”。

#### Session 侧栏 — `DataState<EntitySession[]>`

| 状态 | 呈现 |
|---|---|
| 正常 | session 列表，当前项右侧高亮条 |
| 空 | 实体尚无连接 / Session 时的正常状态；按 `sessionCreation.canCreate` 或连接能力提供入口，观察模式仅展示 |
| 加载 | 3 条骨架行 |
| 错误 | 行内错误条 + 重试，不阻塞 Conversation |
| 进度 | 无（session 数量有界，一次拉完） |

`sessionCount <= 1` 时整个侧栏入口隐藏。
可用的新建会话 / 建立连接入口不能随侧栏一起隐藏；零会话时 `selectedSessionId = null`。

#### Panel B 会话视图 — `ConversationProjection` + `DataState`

| 状态 | 触发 | 呈现 |
|---|---|---|
| 正常 | 投影非空 | 消息时间线 |
| 空 | `totalCount === 0` | 可写会话显示「开始对话」；只读会话显示「暂无消息」及只读原因 |
| 加载（首屏） | 投影未建立 | 消息区骨架 |
| 加载（窗口） | 窗口未覆盖当前视口 | `ListItemPlaceholder` 占位行，保持滚动高度稳定 |
| 加载（历史） | 上翻触顶 | 顶部 spinner，滚动位置锚定不跳 |
| 错误 | reader 抛错 | 全区错误态 + 重试 |
| 进度 | 出站消息 `ui_delivery_status = 'sending'` | 气泡内时钟图标 |
| 瞬时状态 | 可信运行态来源及有效期内的条目 | 居中状态 pill；持久 notify 保留消息与记录上下文，见 3.5.1 |

打开会话时最新一条消息贴底，短会话上方留下空白。用户向上翻阅后，列表记住视口顶部可见消息及其偏移；
附件展开或插入更早的一页时保持该阅读位置。用户滚到底部或点击回到底部按钮后，列表重新跟随最新消息。

未选中实体时 Panel B 显示 `EmptyConversation` 占位，这是**视图空态**而非数据空态。

#### Panel C 详情 — `DataState<EntityDetail>`

| 状态 | 呈现 |
|---|---|
| 正常 | 详情面板 |
| 空 | 实体存在但无 detail：仅渲染从 `Entity` 继承的字段，不显示错误 |
| 加载 | 面板骨架 |
| 错误 | 面板内错误条 + 重试，不影响 Conversation |
| 进度 | 备注 / 标签保存中：按钮 loading + 字段禁用 |

#### Composer

| 状态 | 呈现 |
|---|---|
| 正常 | 可输入可发送 |
| 回答态（§3.5.5） | 锁定为回答 Agent 的问题：文本问题锁定回复锚点、无取消；选项问题以选项代替输入框；`/stop` 仍可发 |
| 只读 | 禁用输入、上传、发送与重试；显示原因，符合条件时显示「启用写入」 |
| 空草稿 | 发送按钮禁用 |
| 发送中 | 按钮 loading，输入框保持可编辑（允许连续发送） |
| 提交失败 / 结果未知 | 保留可恢复输入与失败信息；未知结果使用同一对象和幂等键重试，见 4.2.1 |
| 投递失败 / 部分失败 | 消息显示逐目标进度与原因；自动重试由 executor 管理，人工重投待契约补齐 |
| 附件处理中 | 提交后立即出待发气泡，在气泡内显示排队 / 处理 / 上传进度（§4.2）；输入框保持可编辑 |
| 拖拽悬停 | 全区 drop overlay |

### 5.3 页面视图状态

`types.ts` 中现有的 `MessageHubState` 已落后于实现且无消费点，替换为：

```ts
export type MobileView = 'entity-list' | 'conversation' | 'details'

export interface MessageHubContext {
  viewerDid: DID
  sessionOwnerDid: DID
  mode: 'self' | 'agent_observer'
}

export interface MessageHubViewState {
  context: MessageHubContext
  /* 选择态 */
  selectedEntityId: EntityId | null
  selectedSessionId: SessionId | null

  /* 查询态 */
  query: EntityListQuery

  /* 导航态 */
  mobileView: MobileView
  /** 实体列表的 drilldown 路径，元素为 EntityId。空数组表示在顶层。 */
  entityListDrilldownPath: EntityId[]
  /** inline 展开的实体集合。 */
  expandedEntityIds: ReadonlySet<EntityId>

  /* 面板可见性 */
  showSessionSidebar: boolean
  detailsTarget: 'entity' | 'session' | 'message' | 'profile' | null
  archived: boolean

  /* 布局态（仅桌面端有意义，应持久化到本地） */
  layout: MessageHubLayoutState
}

export interface MessageHubLayoutState {
  entityListWidth: number         // [280, 520]，默认 340
  sessionSidebarWidth: number     // [240, 520]，默认 280
  isEntityListCollapsed: boolean  // 折叠宽度 68
}
```

`self` 要求 viewer 与 owner 相等；`agent_observer` 由 Agent 主页入口加服务端查看授权建立。
选择态、实体归类、未读聚合、分页游标、reader、本地缓存与草稿均在当前 context 内计算。
切换 owner 时取消旧请求 / 订阅，清除当前选择与临时写入确认，忽略旧 context 的迟到响应；
可以恢复目标 context 自己的选择态，不能沿用上一个 owner 的同名 Session。
拒绝授权应显示无权查看，不能回退显示其它 owner 的缓存。

布局常量定义在 `layout.ts`，是 UI DataModel 的一部分（会被持久化），不是纯样式常量。

`isResizingEntityList` / `isResizingSessionSidebar` 属于拖拽过程中的瞬时交互状态，
**不进入** `MessageHubViewState`，留在组件内部 ref/state。拖动由 `paneResize.ts` 的
`usePaneResizer` 驱动（buckyos#638）：拖动中每帧直接写面板 DOM 宽度，`entityListWidth` /
`sessionSidebarWidth` 只在拖动结束时提交一次（随之才重新判定会话列表 / 详情是否转为抽屉；
会话列表拖动宽度被限制在不会转为抽屉的范围内）；pointer 事件挂在 `window` 上，pointerup /
pointercancel / 失去 pointer capture / 窗口 blur / 页面隐藏都会结束拖动并恢复 body 的
cursor 与 user-select，Escape 恢复拖动前宽度；分隔条是 `role="separator"`（非 button，
pointerdown 已 preventDefault，不抢焦点），支持 ←/→ 键盘调整。

#### 5.3.1 会话头：搜索与 ⋮ 菜单（2026-11-09）

桌面端原生群聊的会话头从左到右依次显示 Session 列表、实体与会话标题、搜索、邀请群成员（`+`）和 `⋮`。新建会话的按钮在 Session 侧栏（§4.1.2）。

- **邀请群成员**在手机端位于「更多」菜单。会话标题栏、手机菜单和群资料页共用 `groupForInvite`。打开选人器前，已加载的群只补查一次 `group.check_access(group.invite_member)` 并更新 `group.can.invite`，避免错过角色变更后沿用旧权限，无需重读整份群资料。宿主允许时打开选人器（§3.7），提交时由宿主再校验 `group.invite_member`。普通成员缺少邀请权限时提示「只有管理员能邀请群成员」。管理员被群规则拒绝时提示没有操作权限，连接中断等错误单独显示。
- **`⋮` 菜单**（复用 `EntityListHeader.tsx` 的 `HeaderMenu`）：编辑信息（打开会话详情）、静音 / 取消静音（写当前会话的 `ui.muted`，
  静音时标题旁显示静音图标）、清空聊天记录（危险色，确认后执行，见 §4.5；会话没有消息时禁用）。观察模式只有「编辑信息」；
  通知会话没有「清空聊天记录」。没有当前会话时不显示菜单。
- **搜索**（参照 Telegram，`ConversationSearchBar`）：点击后搜索条取代会话头，输入框自动聚焦；关闭（← / Esc）后焦点回到搜索按钮。
  搜索的是当前会话已加载时间线的**行**（折叠后的消息）：编辑后的正文、附件名、通知卡片标题；不搜索状态行、Action Log、好友 / 群通知卡片、
  已撤回和不可读的消息。查询按空白分词，全部命中才算（大小写与全半角不敏感，`search/model.ts`）。
  输入停顿 200ms 后定位到**最新**一条命中（`scrollToMessage`，居中并闪烁高亮）；`↑` / Enter 到更早一条，`↓` / Shift+Enter 到更新一条，
  计数显示 `n/m`（最新一条为 1）。
- **更早的历史**：后端没有搜索接口，更早的页按需读取。已在最早一条命中上再按 `↑`（或当前已加载范围内没有命中）且 `hasOlder` 时，
  逐页 `loadOlder` 直到出现新的命中或历史读完；一步最多读 20 页，之后再按继续。只要还有未读入的历史，计数后带 `+`，没有命中时显示「暂未找到」而不是「没有结果」。
  搜索期间新到的消息会加入命中列表，当前定位不变。
- 通知会话（`sysnotify:*`）用自己的筛选条，不提供搜索。搜索状态属于组件内部，不进入 `MessageHubViewState`，切换会话即重置。

#### 5.3.2 详情栏的目标与 Agent 面板的入口（2026-11-10）

`detailsTarget` 取值：`entity` / `session` / `message` / `profile` / `agent` / `worklog`。后两种只在自己名下 Agent 的会话里出现（§3.5.9）：
`agent` 是 Agent 面板，`worklog` 是从面板的子会话树打开的工作日志（面板保持挂载，返回即回到原样）。宽度：`message` 与 `worklog` 640，`agent` 380，其余 320；
放不下时是抽屉，Esc 关闭。

- 桌面端：会话头的 Info 按钮（`agent-panel-toggle`）开关面板；开关状态记在 `localStorage`（`buckyos.messagehub.agentPanelOpen.v1`），
  上次开着的，进入任一自己名下 Agent 的会话时恢复，从不默认展开。头像、名字、副标题的点击都打开面板；`⋮` 的「编辑信息」仍打开会话详情。
- 触屏：点标题进入全屏面板；会话历史区上向左滑进入，面板上向右滑返回（`swipe.ts`：单指、水平位移 ≥ 64px 且大于垂直位移的两倍、700ms 内；
  输入框、`data-no-swipe` 的控件、内部可横向滚动的内容上的触摸不算）。输入区不在手势范围内，不影响语音按压。
- `CodeAssistantAppPanel` 不传 `agentPanel`，行为不变。

---

## 6. 分页与聚合

### 6.1 实体列表

- **数据来源**：当前 owner 的 `msg.list_sessions` 各页 + 有权限的联系人 / 群资料 + 待补齐的会话登记。
  普通会话入口以该 owner 的已有 Session 组织实体；联系人可作为创建选择项，父实体可作为层级导航容器。
- **分页策略**：cursor。游标为 `(next_cursor_updated_at_ms, next_cursor_session_id)` 二元组，
  两者任一为 `undefined` 即为末页。
- **页大小**：50（当前实现为 200，偏大，接后端时下调）。
- **排序**：`lastActiveAt` 降序；`isPinned` 的实体恒置顶，置顶组内部同样按 `lastActiveAt` 降序。
- **聚合**：
  - `Entity.unreadCount = Σ session.unreadCount`
  - `Entity.lastActiveAt = max(session.lastActiveAt)`；零 Session 时为 0，无 lastMessage
  - `Entity.lastMessage` 取 `lastActiveAt` 最大的那个 session 的 `last_record`
  - `Entity.sessionCount = 该实体下 session 数`
  - drilldown 面板额外聚合 `Σ children.unreadCount`
- **已知缺陷**：`listAllSessions()` 当前会一次性跟随游标拉完所有 session。
  接后端时必须改为按需分页 + 滚动加载，否则大账号首屏会被阻塞。

### 6.2 会话时间线

- **数据来源**：`msg.list_session`。
- **分页策略**：cursor。游标为 `(next_cursor_sort_key, next_cursor_record_id)`。
- **方向**：首屏 `descending: true` 取最新 64 条；上翻历史继续 `descending: true` 带游标；
  渲染前反转为时间升序。
- **`with_object`**：恒为 `true`。UI 不接受只拿到 record 再逐条 `msg.get_message`。
  无 `msg` 的条目当前被 `sessionItemToMessageObject` 跳过并 `console.warn`——这是数据缺陷信号，
  集成阶段应改为渲染一条「消息不可用」占位而非静默丢弃。
  当前后端加载对象失败会使整页 RPC 失败，应保留页面错误与重试；逐条不可用占位只有在服务返回该记录时才能构造，
  若需单个坏对象不影响整页，还要补服务端局部失败语义。
- **已知缺陷**：`createSessionApiReader()` 当前 `descending: false` 从头拉完整个会话。
  长会话必须改为「最新一页 + 向上增量」。
- **窗口物化**：当前 `DEFAULT_PAGE_SIZE = 32`，`INDEX_SCAN_PAGE_SIZE = 128`。
  原型一次性扫描建立索引；真实接入只对已加载历史建立索引，向前扩展时保留 record_id 锚点，
  不为了得到 totalCount 或虚拟列表索引预先扫描整段远端历史。
- **时间分隔符**：相邻消息间隔 `TIMESTAMP_GAP_MS = 30 min` 时插入一条 `timestamp` 条目。
- **状态条目**：`tail` 位置的状态 pill（typing / processing）不参与持久投影，
  由 `statusItemsSignature` 单独比对，避免每次状态变化触发全量重建。

### 6.3 Session 列表

一次性拉取，不分页。单实体 session 数预期 < 50。按个人置顶优先、`lastActiveAt` 降序、稳定 Session ID 升序排列。归档过滤先于活动列表排序。

上述一次性列表是 mock 假设。真实 Sidebar 消费按需加载的 Session 集合，不能为满足实体聚合而先拉完 owner 的全部会话。
跨页完整计数、置顶及活动排序应由同口径服务投影支撑。

### 6.4 未读聚合口径

| 层级 | 口径 |
|---|---|
| Session | `SessionSummary.unread_count`，后端按 `RecipientState = UNREAD` 计数 |
| Entity | Σ 其下 session 的 unread_count |
| 全局 | 登录用户 owner 下全部唯一 Session 的未读和（含未归类、排除子实体重复计数），供 App 图标 badge |

静音（`isMuted`）**不减少**未读计数，只改变 badge 配色与提醒行为。这是原型已确立的口径，保持不变。
请求箱和归档会话仍属于 owner 的唯一 Session 统计，筛选入口不重复贡献 badge。
不参与 lastActiveAt 的持久消息仍可能有 UNREAD 记录；不能用活动类别判定替代阅读状态统计。
当前 mock 只为有效普通入站消息增加未读，且尚无真实阅读状态更新，不能据此验证服务端未读口径。
Agent 视角仅展示 Agent 自己的未读聚合，不加入用户 App badge；观察不调用阅读状态更新、
`msg.set_read_state` 或持久化 Agent 的 `ui.last_read_sort_key`。

### 6.5 本地阅读状态与对端回执

- 被折叠的 edit 记录随承载它的气泡一并标为已读（§3.5.4）。

- 本地已读：自己的会话处于可见且贴底状态时，对确实已展示的入站记录调用
  `msg.update_record_state(record_id, READ)`；SENT 不具有阅读语义。大批记录可补 owner 范围的批量接口，
  不能靠消费型 `msg.get_next` 推进 UI 历史或抢占 Agent 待处理消息。
- 未读数以服务端 `SessionSummary.unread_count` 为准；仅在成功写入后确认本地减少，失败或迟到新消息须重读对账。
  已归档记录的阅读更新与会话归档保留未读需按 §4.5 分离，不能强行执行现有非法状态迁移。
- `ui.last_read_sort_key` 仅是个人展示水位，不改变 mailbox 未读；同 sort_key 的记录还需 record_id
  才能无歧义定位阅读边界，批量接口应定义完整游标。
- 对端回执：`msg.set_read_state(group_id, msg_id, reader_did, status, ...)` 写 MsgReceiptObj，
  不修改 MailboxRecord；`msg.list_read_receipts` 查询该回执。当前实现只保存于内存，重启即丢失，
  没有完整的私聊回执及持久发布能力。不得为私聊伪造 group_id，也不得承诺跨端持久的已读回执。
- 回执读取 / 写入需校验 reader 与当前身份 / 群关系；Agent 观察不执行任何阅读或回执写入。

### 6.6 增量更新、事件与断线恢复

当前 API reader 仅全量读取一次再 append；它无法反映已加载消息投递变化、删除和会话重新归类。
接入时需在已加载集合上支持按 `(ownerDid, recordId)` upsert / remove，保留 msg_id 索引、分页边界和滚动锚点。
记录修改但总数不变也要触发投影 / 展示更新；重新归类需同时使旧、新 Session 摘要与历史失效。

`msg_center` 已在提交后发布 mailbox 与 delivery changed 事件，但它们是可丢失的刷新信号，
delivery 事件按 transport/executor 组织，没有现成的 viewer / owner / Session 订阅契约。
UI 通过有权限的 owner/session 事件投影或受控轮询触发 Session API 重读，不读取 DELIVERY_QUEUE。
只补拉末尾新消息不能发现旧记录更新 / 删除；需定向重读受影响记录 / 已加载页，或补有变更游标的接口。
首次进入、重新联网及恢复前台须对账摘要和已加载状态；重复事件按稳定记录键去重，缺失 / 乱序事件不得回滚权威状态。
投递完成（SENT / 失败 / DEAD）时 msg-center 对发送方的 SENT 记录再发布一次 box changed（`operation: "delivery"`），
已有的 owner 订阅即可刷新送达状态（2026-09-30，MH2U-6）；事件不可用时，发送后若仍有本人消息处于发送中，
按 0.3 / 0.7 / 1.5 / 3 / 5 / 8 秒退避重读尾页，不等 20 秒摘要轮询。
切换 owner 取消订阅和旧请求，丢弃迟到结果。具体事件网关或轮询实现不预设新的 RPC 名称。

---

## 7. 字段稳定性分级

- **Frozen**：前后端共同依赖，变更是高影响事件。
- **Extensible**：可演进，新增取值不影响现有消费者。
- **Volatile**：实现细节 / 原型态，集成阶段可能变。

### Entity

| 字段 | 稳定性 | 说明 |
|---|---|---|
| `id` | Frozen | 规范化 DID，实体主键 |
| `type` | Extensible | 可能新增实体类型（如 `device`） |
| `domain` | Frozen | 驱动权限差异，只有两值 |
| `name` | Frozen | 核心展示字段 |
| `unreadCount` | Frozen | 聚合口径见 6.4 |
| `lastActiveAt` | Frozen | 默认排序键 |
| `lastMessage` | Extensible | `MessagePreview` 可能增加富摘要字段 |
| `lastActivitySessionId` | Frozen | 决定点击实体后打开哪个会话 |
| `sessionCount` | Frozen | 决定 Session 入口是否出现 |
| `tags` | Extensible | 系统标签 + 用户标签合并 |
| `sources` | Extensible | 平台标识开放集合 |
| `sessionCreation` | Extensible（目标） | owner / 实体级策略与有效能力，后端待补齐 |
| `isPinned` / `isMuted` | Frozen | 落在 ui_session KV |
| `isOnline` / `statusText` | Volatile | presence 模型尚未定稿（PRD §18.6） |
| `children` / `childrenMode` / `childrenSections` / `drilldownDescription` | Volatile | 子实体来源与 drilldown 配置仍在演进 |
| `avatar` | Extensible | 已接入渲染；联系人随事件（本人资料/Agent 变更）与每 60s 重读刷新 |

### EntitySession

| 字段 | 稳定性 | 说明 |
|---|---|---|
| `id` / `ownerDid` | Frozen（目标） | 后端 session_id 原值与所属身份共同构成引用 |
| `entityId` | Extensible | 归属关系，未归类时为 null |
| `binding` / `origin` / `access` | Extensible（目标） | 稳定连接、创建来源与有效读写能力，后端待补齐 |
| `title` | Frozen | 永远非空 |
| `titleSource` | Extensible | 可能新增来源 |
| `kind` | Extensible | PRD §11 明确会扩展 Conversation Type |
| `unreadCount` / `lastActiveAt` | Frozen | |
| `source` | Extensible | 平台开放集合 |
| `lastDelivery` | Extensible | 映射自 `SessionDeliveryOverall` |
| `lastMessage` | Volatile | 当前 Session 列表未展示 |
| `isPinned` / `isMuted` | Extensible | |
| ~~`isActive`~~ | 废弃 | 由选择态判定，不再作为数据字段 |

### MessageObject / ui meta

| 字段 | 稳定性 | 说明 |
|---|---|---|
| `from` / `to` / `kind` / `created_at_ms` | Frozen | 协议字段 |
| `content.content` / `content.format` | Frozen | |
| `content.refs` | Frozen | 附件与图片的唯一承载位 |
| `to_session` | Frozen | 出站消息的会话归属依据（MsgObject v2） |
| `thread.topic` | Extensible | 只作标题提示（3.3.1），不作会话键 |
| `ui_message_id` / `ui_session_id` | Frozen | |
| `ui_sender_name` | Extensible | |
| `ui_delivery_status` | Extensible | `read` 态待接 read_receipts |
| `ui_item_kind` / `ui_status_type` | Volatile | 状态消息规范未定稿（PRD §18.7） |
| `content.title` | 未消费 | 协议已定义，当前通用渲染未读取 |
| `content.machine` | Extensible | Action renderer 已读取 intent/data，未知动作或版本保留摘要 |
| `workspace` / `expires_at_ms` / `nonce` / `relates_to` / `mentions` | 未消费 | `nonce` 由发送方随机填写；v2 已删除 `proof`（签名改用 JWT 形式），它是保留键，不能出现在对象中 |

### EntityDetail

| 字段 | 稳定性 |
|---|---|
| `bindings` | Frozen（含 `endpointDid`，回复外部平台必需） |
| `accessLevel` / `isVerified` | Frozen |
| `note` / `tags` | Frozen（可编辑） |
| `memberCount` | Extensible |
| `bio` / `contactSource` / `createdAt` | Extensible |

---

## 8. Mock 数据契约与覆盖边界

当前 mock 字段和交互现状以 [当前 UI Model Data](../../../../../../product/message_hub/MessageHub_Current_UI_Model_Data.md)
及 [原型交付说明](../../../../../../proposals/messagehub-ui-prototype/IMPLEMENTATION.md) 为准。下面区分已经模拟的能力与真实接入缺口；
不再沿用 v0.3 中把空会话、失败注入和 Agent 观察全部列为缺失的旧盘点。

| 场景 | 原型现状 | 真实接入还需验证 |
|---|---|---|
| Entity、父子结构、多 Session、长历史 | 已有 seed、可变 store 与虚拟列表 | 原始群目标归属、真实 DID 归一和未归类会话 |
| 手工创建、空历史、首条消息 | 已有 mock 交互 | 持久登记、首条消息沿用 ID、远端上下文真实创建 |
| 归档、恢复、删除水位 | 已有 mock 交互 | 独立生命周期、阅读状态保留、并发消息和重启恢复 |
| 多 tunnel、同实例不同上下文 | 已有 Personal / Work 与 General / Design seed | 真实实例 / 端点绑定、同名 topic 不碰撞、发送不换路 |
| Agent 观察、拒绝、owner/viewer 缓存隔离 | 已有 mock 交互 | 服务端授权、旧 API reader 身份作用域及迟到响应 |
| tunnel 只读、确认、连接失效 | 已有 mock 交互 | native 路由、群 action 权限与字段编辑能力 |
| 共享 / 成员状态、Action 过滤 | 已有 mock 交互与 renderer | 权威 revision、可靠日志发布、GroupEvent / 平台回显对账 |
| runtime、消息 / 投递事件、时钟 | DEV 可注入 | 可信运行态与到期、真实事件 / 轮询及旧记录更新 |
| 初始化 / 操作失败 | 已有 delayMs / failNext 与重试 | RPC ok:false、结果未知、逐目标失败和 duplicate_risk |
| 文本 / 附件草稿 | 已有本地 File 持久化；发送仍拼摘要 | 对象上传、cyfs:// / 无 hint 引用、通用附件下载与局部失败 |
| 请求箱、本地已读、回执 | 未实现真实协议流程 | REQUEST_BOX 准入、mailbox 已读与回执分离、回执持久性 |
| 按需分页、非追加更新 | mock 可注入；旧 API reader 仍全量读取 | 大账号首屏、旧消息更新 / 删除 / 重新归类、断线补拉 |

原型行为覆盖不代表本表最后一列已完成；真实接入验收统一见 §9.4。

### 8.1 输入模型样例

`composerDraftSchema`：

| 类别 | 样例 | 预期 |
|---|---|---|
| 合法 | `{ content: 'ship it', attachments: [] }` | 通过 |
| 合法 | `{ content: '', attachments: [imageItem] }` | 通过（纯附件） |
| 非法 | `{ content: '   ', attachments: [] }` | `messagehub.composer.emptyDraft` |
| 非法 | `{ content: 'x'.repeat(32_769), attachments: [] }` | 长度上限错误 |
| 非法 | 65 个附件 | 数量上限错误 |
| 默认值 | `{}` | `{ content: '', attachments: [] }` 后被 refine 拒绝 |

`entityNotePatchSchema`：

| 类别 | 样例 | 预期 |
|---|---|---|
| 合法 | `{ note: '设计系统负责人', tags: ['work'] }` | 通过 |
| 非法 | `{ note: 'x'.repeat(281) }` | 长度上限错误 |
| 非法 | `{ tags: [''] }` | 标签不可为空串 |
| 编辑回填 | 从 `EntityDetail` 取 `{ note, tags, accessLevel }` | 表单 defaultValues |

---

## 9. KRPC 映射

服务名：`msg-center`。`datamodel/sessionApi.ts` 仅封装了 3 个方法，当前 MessageHub 主视图使用 mock store，未调用这些真实 API。
以下现有 RPC 名称不表示目标能力已完整实现；新增契约单列在 §9.3。

### 9.1 读取路径

| UI DataModel | KRPC 方法 | 变换 |
|---|---|---|
| `Entity[]` | `msg.list_sessions` + `contact.list_contacts` + `group.list_by_member` | 三路合并；群名取 `GroupDoc.profile.name`，见 3.2 / 3.7 |
| `Entity.id` | `contact.resolve_canonical_did` | 别名 DID 归一 |
| `Entity.unreadCount` | `SessionSummary.unread_count` | Σ 聚合 |
| `Entity.lastMessage` | `SessionSummary.last_record.msg` | 见 3.5.2 摘要规则 |
| `Entity.lastActiveAt` | 独立的有效消息活动时间（后端待补齐） | max(session.lastActiveAt)，不含状态 / Action Log |
| `EntitySession[]` | `msg.list_sessions(owner=context.sessionOwnerDid)` | 按 3.2.1 分组；空 Session、绑定与能力需补齐登记契约 |
| `EntitySession.title` | `ui_session.get_state('ui.title')` / 待实现共享状态读取 / `msg.thread.topic` | 见 3.3.1 |
| `EntitySession.isPinned/isMuted` | `ui_session.get_state` | KV 反序列化 + schema 校验 |
| `EntitySession.lifecycle` / `lastActiveAt` / `requestCount` | `msg.list_sessions(lifecycle: 'all', order_by: 'activity')` 的 `lifecycle` / `last_activity_ms` / `request_count` | 服务端按活动时间排序并给出同口径游标 |
| `MessageObject[]` | `msg.list_session`（当前 owner，`with_object: true`，最新页 + 向上分页） | `api/reader.ts::itemToMessage`，记录上下文置于 `ui_record` |
| 附件对象 / 内容 | `GET /kapi/msg-center/objects/{obj_id}[/content]?context_path=[<session MailboxAddress>/]<msg_id>`（Bearer 会话 token） | `api/objects.ts`，`context_path` 由 `objectContextOf` 给出（携带附件的消息，编辑后是最新一次编辑）；msg-center 只经该消息在 `attachments` 桶的绑定代读，其他 Zone 的附件没有绑定时 `/content` 先拉取、描述只问来源；群 / Session 展示文件（EXT-04）用 `displayContext(<session MailboxAddress>)` = `<session>/_display`；`uri_hint` 只作提示 |
| 收藏附件 | `msg.collect_attachment {obj_id, context_path}` → `{bucket_id: "user/msg-center/<user>/collected", key}` | `ObjectAccess.collect`；之后经 `/bucket/v1/<bucket_id>/<key>` 读，消息撤回不影响 |
| 存到我的文件 | `msg.prepare_save_attachment {obj_id, context_path, inner_path?}` → `{obj_id, kind}`，再 NFSP `commit_object {parent, name, obj_id, overwrite}` | `ObjectAccess.prepareSave` + `components/saveToZone.ts`：系统选择器 `save` 模式选位置和名字；文件夹不覆盖，同名时重新拉起选择器。附件卡、缩略图、内联图、文件夹及其中的每个文件都有“存到我的文件”；下载到本机只在非触屏设备上保留；访客页没有 |
| `ui_message_id` | `SessionMessageItem.record_id` | 直接 |
| `ui_delivery_status` | `SessionMessageItem.delivery.overall` | 枚举映射，见 3.5 |
| `ui_sender_name` | `MailboxRecord.from_name` | 缺失时回落 DID |
| `EntityDetail` | `contact.get_contact` / `group.get_doc` | `Contact` / `GroupDoc` → `EntityDetail` |
| `GroupInfo` | `group.get_doc` / `group.list_members` / `group.list_sessions` / `group.check_access` | 见 3.7 |
| `AccountBinding.endpointDid` | `Contact.bindings[].endpoint_did` | 直接 |
| `EntityDetail.accessLevel` | `Contact.access_level` | `SCREAMING`→`snake` 已由 serde 处理 |
| 请求记录及准入提示 | `msg.list_session` 的 box_kind / `msg.list_box_by_time` 的 REQUEST_BOX + `contact.get_contact` | 保留记录来源；当前已为 Friend 时不显示会话顶部待接收 / 拉黑提示，历史请求计数仍可在详情查看；请求处理状态与跨页计数待补齐 |
| 群操作能力 | `group.check_access` | 按 actor 和 action（`session.post` 带 session_id）查询，远端托管群只查询 `group.invite_member`，不带 session_id |
| 回执详情 | `msg.list_read_receipts` | 独立于 mailbox 与 delivery；当前持久性限制见 6.5 |
| 通知卡片状态 / `?notify=` 深链 | `notify.get { notify_id }` | `NotifyView`，见 3.5.6；`notify.list` 已封装（`datamodel/sessionApi.ts`），卡片未用 |
| `input` 通知的任务快照 | TaskMgr `get_task`（登录用户自己的权限）+ kevent `/obj/taskmgr/<task_id>/changed` | 只取 `revision / phase / result`，用于提交前的 CAS |

Agent 面板的读取（§3.5.9）不经 msg-center：`home.summary`、`ui.conversation`、`session.work_tree`、`deliveries.recent` 调 Agent 自己的
OpenDAN 服务（`/kapi/<agent_id>`）。

### 9.2 写入路径

Agent 的控制同样调它自己的 OpenDAN 服务：`session.stop {sid, scope: 'turn' | 'session'}`、`session.pause {sid}`、`session.resume {sid}`、
`ui.rotate {sid}`（§3.5.9）；撤回输入是一条 redact 关系消息，走下表的发送路径。

| UI 动作 | KRPC 方法 | 请求体 |
|---|---|---|
| 发送消息 | `msg.post_send` | `{ msg: MsgObject, idempotency_key }`，见 4.2.1 |
| 本地标记已读 | `msg.update_record_state` | `{ record_id, new_state: 'READ' }`，自己的已展示入站记录；批量水位待补，见 6.5 |
| 写入群消息回执 | `msg.set_read_state` | group_id / msg_id / reader_did / status；不清除邮箱未读，当前仅内存保存 |
| 单条记录状态变更 | `msg.update_record_state` | RecipientState；不能代替 Session 生命周期 |
| 通知：知道了 / 忽略（`notice`） | `notify.ack` / `notify.dismiss` | `{ notify_id }` → `NotifyView` |
| 通知：回答 / 忽略（`input`） | TaskMgr `commit_result` | `{ task_id, result: {kind: 'human', action, values, submitted_by, submitted_at}, expected_revision }`；先到先得，见 3.5.6 |
| 仅为我删除消息 | `msg.update_record_state` | `{ record_id, new_state: 'DELETED' }`；`msg.list_session` 不再返回该记录，对端不受影响 |
| 转发消息 | `msg.post_send` | 目标 Session 的新消息，正文与 `data_obj` 引用取自原消息 |
| 置顶消息 | `ui_session.update_state` | `{ owner, session_id, key: 'ui.pinned_message', value: PinnedMessage \| null }` |
| 会话归档 / 恢复 / 彻底删除 | `msg.archive_session` / `msg.restore_session` / `msg.delete_session` | `{ owner, session_id }`；保留阅读状态、删除水位和共享对象引用，见 4.5 |
| 清空聊天记录 | `msg.clear_session`（未登记的会话先 `msg.create_session`） | `{ owner, session_id }`；返回 `OwnerSessionState`，水位推进到现有最新记录，见 4.5 |
| 手工创建空会话 | `msg.create_session` | `{ owner, peer_did, title?, binding?, session_id?, set_default?, memory_mode? }`；返回 `OwnerSessionState`（带 `memory_mode?`） |
| Agent 的默认会话 | `msg.get_default_session` | `{ owner, peer_did, native? }`；返回 `DefaultSession`，没有就选定或新建并记下，见 §3.3.7 |
| 记录的默认会话与对话列表 | `msg.list_conversations` | `{ owner, peer_did }`；返回 `{ default?, conversations }`，后者取自 Agent 的信箱，含渠道会话；只读 |
| 设默认会话 | `msg.set_default_session` | `{ owner, peer_did, to, to_session? }`；返回 `DefaultSession` |
| 个人显示标题 / 描述 / 置顶 / 静音 | `ui_session.update_state` | `{ owner, session_id, key, value }`，带 `owner` 走 owner 范围表；草稿仅存 viewer 本地 |
| 编辑备注 / 标签 / 访问级别 | `contact.update_contact` | `ContactPatch` |
| 拉黑 | `contact.block_contact` | |
| 临时授权 | `contact.grant_temporary_access` | |
| 会话重新归类 | `msg.update_record_session` | 仅可信后端/Agent 使用，UI 暂不暴露 |
| 建群 | `group.create` | `{ idempotency_key, profile: { name }, invitations: [{ member_did }] }`；不带 proof，由 token 认证的调用者直接成为 Owner |
| 修改群资料 | `group.apply_config` | `{ group_did, expected_revision, idempotency_key, patch: { profile: { name, description } } }` |
| 邀请 / 移出或撤销邀请 / 退出 / 解散 | `group.invite_member` / `group.remove_member` / `group.leave` / `group.delete` | `{ group_did, member_did?, idempotency_key }`；`invite_member` 返回 `{ invite_id, member_did, expires_at_ms, state }` |
| 审批 / 角色 / 禁言封禁 | `group.approve_member` / `group.reject_member` / `group.update_member_role` / `group.moderate` | `{ group_did, member_did, role? | blocked? | muted_until_ms?, idempotency_key }` |
| 转让群主 | `group.transfer_owner` → `group.accept_owner_transfer` / `group.cancel_owner_transfer` | 群主 `{ group_did, member_did }` 得 `{ transfer_id, expires_at_ms }`；目标成员 `{ group_did, transfer_id }`；群主取消 `{ group_did }` |
| 邀请链接 | `group.create_invite_link` / `group.revoke_invite_link` | `{ group_did, expires_at_ms?, max_uses?, require_approval? }` → `{ token }`；`{ group_did, token }` |
| 接受邀请 | `group.accept_invitation` | `{ group_did, invitation_id, member_did? }`；`member_did` 仅 Agent 的 owner 代为接受时传 |
| 申请 / 链接入群 | `group.request_join` | `{ group_did, invite? }`；返回成员记录（`state` 为 `active` 或 `pending_admin_approval`） |
| 新建 / 修改 / 归档 / 删除群会话 | `group.create_session` / `group.update_session` / `group.archive_session` / `group.delete_session` | `{ group_did, title?, description?, idempotency_key }`；其余带 `session_id` 与记录 `expected_revision`，`update_session` 可带 `add_members` |
| 会话参与者 | `group.list_session_members` | `{ group_did, session_id? }` → `{ items: [{ member_did, kind, role?, entity_kind?, state }], complete, revision }` |
| 会话成员 / Guest | `group.remove_session_member` / `group.leave_session` / `group.invite_session_guest` / `group.accept_session_invitation` | `{ group_did, session_id, member_did?, expected_revision?, idempotency_key? }`；接受为 `{ group_did, session_id }` |
| 共享状态 / 成员状态 | `group.get_shared_state` + `group.update_shared_state` / `group.get_member_state` + `group.update_member_state` | `{ group_did, session_id?, expected_revision, set: { title | description | announcement | nickname }, unset: [...], idempotency_key }` |
| 已读水位 | `group.list_messages` + `group.get_read_markers` / `group.update_read_marker` | `{ group_did, session_id?, after_seq, limit }`；`{ group_did, session_id?, session_seq }` → `{ count, readers?, visibility? }`；`{ group_did, session_id?, last_read_seq }` |
| 发送群消息、编辑 / 撤回 / 回应 / 回复、@提及 | `msg.post_send` | `to = [group_did]`、`kind = 'group_msg'`、具名 Session 带 `to_session`；关系消息带 `relates_to { rel, target, key? }`，提及带 `mentions { dids?, all? }` |

所有写动作都校验当前 context；Agent 观察首期禁用整张写入表，而不只是隐藏 Composer。

### 9.3 后端集成依赖与实现边界

2026-09-07 状态：#7、#10、#13、#15 已实现（会话登记、viewer → owner 授权、owner 范围 UI 状态、生命周期、活动排序与游标）；
#5 已实现对象访问与上传通道；#4、#6、#14、#16 前端已按现有 RPC 接入，仍缺本节列出的后端契约；
#1、#2、#3、#8、#9、#11、#12、#17 未实现，UI 以只读或按需读取呈现。

1. **实体列表没有单一接口。** 目前需要 UI 端做三路合并 + N 次 `resolve_canonical_did`。
   集成应控制首屏请求数，并提供完整的计数与分页排序；优先复用现有读取和批量能力。
   是否新增实体聚合端点由实现方案与性能验证决定，本次不预设 `msg.list_entities` 为现有 RPC。
2. **`SessionSummary` 缺 `last_delivery`。** 当前要拿到会话级投递失败，必须再调一次 `msg.list_session`。
   建议在 `SessionSummary` 上补一个聚合投递态。
3. **`ui_session` KV 无批量读取的按 owner 维度接口。** `ui_session.list_state` 是按 `session_id` 的，
   首屏 N 个会话就要 N 次调用。需要一个按 owner 批量拉取的形式。
4. **本地已读与回执。** 按 §6.5 修正调用；需补批量阅读边界、回执持久化 / 发布与私聊契约。
   当前 group_id 必填和内存 receipts 不能被解释为完整的跨端已读能力。
5. **附件访问与上传。** 接通对象 ID 到可授权下载 / 预览的通道，再接上传；必须覆盖 Telegram 的
   `cyfs://` 和无 uri_hint 的引用。4.2.1 的 named_store 引用构造须与 content_mgr 对齐。
6. **运行态与 presence。** Telegram 已读写 `ui_session` 的 active / typing / status_line，
   但缺成员 DID、有效期和完整 owner 隔离；不能直接映射为原型 RuntimeState 或 Entity.isOnline。
   需明确可信生产者、会话绑定及过期规则；无权威来源时显示未知，不能把断线缓存当在线。
7. **稳定会话登记与空会话。** 当前列表从 mailbox 索引派生，没有手工创建 / 连接创建的空 Session 契约。
   需支持幂等登记、重启恢复、首条消息沿用 ID，并显式返回 owner、对端、连接及远端上下文绑定。
   消息时间线继续由 mailbox 重建；登记元数据不能伪装成消息，也不能只藏在可重建的索引或 UI KV 中。
8. **跨 tunnel 隔离与发送上下文。** 当前 `derive_session_id` 直接优先使用 `to_session`（v1 为 topic），未按连接隔离。
   需保证不同实例 / 端点 / 远端上下文独立，同一连接双向一致，且每条持久消息都有归属。
   本地 Session 选择与外部 thread 回复之间的显式映射尚无完整契约；不得把本地 ID 塞入远端 thread 字段。
9. **创建策略与写入能力。** 需提供 `(owner, entity)` 创建策略存储、tunnel 多会话 / 远端创建能力、
   有效发送与展示编辑权限的读取和校验。后端必须校验创建及发送，不能只依赖 UI 按钮状态。
10. **Agent 视角授权与状态隔离。** `list_sessions/list_session` 已有 owner 参数，
    但当前 `msg_center.rs` 对应 handler 未使用 `RPCContext`；不能据此认定已支持跨 owner 授权。
    需核实并补齐 viewer → owner 读取权限，首期禁用代理写入，并将 `ui_session` 持久键及接口补为 owner 范围。
    后续代发另行提供 Agent 发送授权与真实操作者审计，不能只改 `MsgObject.from`。
11. **共享 / 成员状态。** 需补权威会话引用、成员 DID 维度、revision、字段权限及幂等修改，
    与旧 `ui_session` 个人偏好 / tunnel 运行态分开。模型见状态与日志主文档 §2–§3。
12. **Action Log。** 复用 event / machine 载荷，补权威状态更新与日志登记的一致性、持久发布恢复，
    以及 GroupEvent / 外部事件的映射、确认、去重与乱序对账。GroupMgr 当前持久化 group_events，
    尚未将其发布为 Session 时间线中的统一日志；前端已有 mock Action renderer 不代表后端已完成。
13. **Session 生命周期。** 归档保留阅读状态、恢复和删除水位需独立持久化，
    不用 RecipientState.ARCHIVED/DELETED 代替；成功条件和共享对象处理见 §4.5。
14. **请求处理。** REQUEST_BOX 的入口可消费已有记录；接受后的历史处理、请求处理状态、
    owner 范围的计数与分页须补服务契约，联系人授权变化不会自动迁移旧记录。
15. **有效消息活动时间。** 当前 list_sessions 按 MAX(updated_at_ms) 排序，不能满足 §1.4a；
    需独立的 lastActiveAt 与同口径分页游标。未读仍按记录阅读状态统计，不能随活动过滤。
16. **增量刷新。** 补适合 owner/session 的授权事件投影或受控轮询与补拉；
    现有 executor delivery 事件不是 UI 订阅 API。记录状态、删除及重新归类须可对账，见 §6.6。
17. **投递诊断与人工重投。** 复用现有 per_target 与 DeliveryError；不丢弃提交结果。
    若开放人工重投，需另定按目标授权、幂等及 duplicate_risk 处理，不能用 post_send 整条重发替代。

本节列出真实接入依赖，不要求本次文档更新实现这些能力，也不把待实现能力当成新 RPC。
共同设计边界见 [Message Center §5](../../../../../../design/message_hub/Message%20Center.md)。

### 9.4 接入验收条件（2026-09-07 执行记录）

验证载体：R = `test/test_msg_center/test_messagehub_sessions.ts`（真实 zone RPC，用户 token）；
E = `tests/e2e/real/messagehub.real.spec.ts`（真实 zone UI，1440 / 375）；U = `cargo test -p msg_center`；
D = `tests/datamodel/messagehub-projection.test.ts`（投影夹具）。

| 场景 | 必须满足的结果 | 状态 |
|---|---|---|
| 群 topic 会话交替出现成员 INBOX 副本与 SENT | 用原始群目标 / 权威绑定归属，实体不变成 owner；多目标不取第一人猜测 | D 通过（群 tag / group_msg 目标 / 多目标进入未归类）；真实 zone 无群数据，未在 R / E 覆盖 |
| 阅读自己的入站消息 / 查看 Agent 会话 | 前者成功后 mailbox 未读减少；回执写入不代替该更新；后者无阅读或回执写入 | E（观察无 Composer、Manage / 偏好禁用）、R（观察者的 update_record_state / archive / ui_state 被服务端拒绝）；本地已读经 `update_record_state` 后再重读摘要 |
| post_send 正常返回 ok:false / 返回超时 | 展示真实拒绝原因；结果未知重用原对象及幂等键，不产生双消息 | R（ok:false reason、同幂等键重放同 msg_id、删除后重放不复活）；超时路径按同幂等键重试，未在真实 zone 制造超时 |
| 多目标部分成功、后台重试、cyfs-cached | 展示逐目标事实与风险；暂存不算送达；不重新投递已成功目标 | D（partial_failed / duplicate_risk 投影）+ 渲染器展开逐目标；真实 zone 单目标，未覆盖多目标 |
| 归档 → 刷新 → 恢复，删除后并发新消息 / 旧消息重放 | 保留归档前阅读状态与活动时间；删除水位以前的本 owner 历史不复活，不影响其它 owner | U（含另一 owner 不受影响、水位后新消息重新可见）、R、E 通过 |
| 陌生人请求、临时授权到期、拉黑 | 请求来源可辨；查看不授权；接受后的旧请求处理按服务契约反馈 | E（REQUEST_BOX 横幅 / 逐条标记、观察者无准入按钮）；准入动作复用 contact RPC，接受后的旧记录迁移契约未实现（明确提示保留在请求箱） |
| native 无路由、群无发言权、共享字段无编辑权 | 对应能力关闭且有原因，不因 native 或本地托管开放按钮 | E（共享 / 成员编辑禁用并说明）；群走 `group.check_access`（真实 zone 无群，未覆盖）；native 无路由由 post_send 拒绝并展示原因（R 用未知 tunnel 验证） |
| Telegram 图片 / 文件、无 uri_hint、单附件不可用 | 按 obj_id 访问；保留文件入口与正文，错误局部展示 | E（上传 → `cyfile:` 引用 → 对象路由 401 / 200）；对象缺失时局部“附件不可用 + 重试”；真实 Telegram 媒体消息未出现在测试数据中 |
| 不同 owner 使用同名 sessionId | API reader、缓存、偏好、游标和迟到响应隔离；服务端拒绝越权读取 | U（owner UI 状态隔离、越权读写拒绝）、R（越权读取拒绝）；前端缓存按 `(viewer, owner, session)` 键 |
| 老消息投递变化、删除、重新归类，断线后恢复 | 按记录更新已加载列表、旧 / 新 Session 摘要，保持滚动锚点，无重复或陈旧条目 | 已实现按 record_id upsert / remove 与锚点保持（D 覆盖 upsert 语义）；轮询 / kevent 只对账最新页，更早记录的变更游标未实现 |
| 大量会话 / 长历史、状态修改引起 updated_at 变化 | 首屏按需分页，有效消息活动排序跨页一致，不先拉全量数据 | U（READ / event 不改活动顺序、limit=1 分页游标一致）；前端首页 50 条 + “加载更多”，历史最新 64 条 + 向上翻页 |
| Action / 运行态 / 持久 notify | GroupEvent 日志按权威来源去重；运行态到期；持久消息不因类型被丢弃或漏计未读 | U（event 记录不解除归档、仍计未读）；运行态 typing 30s / status_line 10min 到期（E 中显示 processing）；GroupEvent → Action Log 发布未实现 |

P1（记录语义、提交结果、会话生命周期、请求准入、授权边界）与附件通道、增量加载已执行；
多目标投递、群权限、Telegram 媒体、老记录变更游标与 GroupEvent 日志仍待真实数据或后端契约。

---

### 9.5 访客页（Session Only，`/messagehub/guest`）

受限会话（专属邀请或自助注册的 Limited 账号、DID 登录的 External）不读 owner 收件箱、联系人或通知，访客页（`guest/`）只走 host 群存储：

| 用途 | KRPC / HTTP |
|---|---|
| 群名、入口方式 | `group.get_doc`；Control Panel `auth.entry.describe {service:"msg-center", entry_id:<group_did>}`（已叠加 Zone 开关） |
| 待接受的邀请 | `group.list_by_member` 的 `session_invitations` |
| 加入 / 发起咨询 | `group.accept_session_invitation {group_did, session_id, idempotency_key}`；`group.submit_guest_request {group_did, request_id}` |
| 会话、成员、消息 | `group.list_sessions`、`group.list_session_members`、`group.list_messages`、`group.update_read_marker` |
| 消息与附件对象 | `GET /kapi/msg-center/objects/<id>?context_path=<session MailboxAddress>/<msg_id>`，展示文件为 `<session MailboxAddress>/_display`；无上下文时受限会话被拒 |
| 发送 | `msg.post_send {msg:{from:<caller DID>, to:[group], kind:"group_msg", to_session}, idempotency_key}`（首期不带附件） |

拒绝一律按 `access_denied` 的 `reason` 分支；未开放与不存在对访客相同（`resource_grant_missing`）。对象缓存按 `identityKey` + 上下文 + 对象 id 隔离，身份变化时清空并回收 Blob URL。

## 10. 与原型现状的差异清单

本文档相对 `MessageHub_Current_UI_Model_Data.md` 记录的实现现状，需要在集成阶段落地的改动：

| # | 改动 | 原因 |
|---|---|---|
| 1 | mock Entity.id 已 DID 化；接入真实联系人归一与群目标推导 | 群成员副本的 record.to 不是群 DID |
| 2 | `Entity.lastMessage` 由 session 摘要派生，不再独立 mock | 消除两套并行数据 |
| 3 | mock 已消费 `Entity.lastActiveAt` 作为排序键 | 真实后端仍按通用 `updated_at_ms` 排序，必须新增活动时间及分页游标 |
| 4 | `Entity.source: string` → `sources: string[]` | 一个实体可有多个平台绑定 |
| 5 | 新增 `Entity.domain` / `sessionCount` / `lastActivitySessionId` | PRD §12.4/§15.1 权限差异与默认会话选择 |
| 6 | mock 已删除 `isActive`，共享标题与个人覆盖分开；实际类型仍名 `Session` | `EntitySession` / `titleSource` / `lastDelivery` 为后端集成目标命名 |
| 7 | `EntityDetail.bindings` 改为必填，新增 `accessLevel` / `isVerified` / `contactSource` | 权限区块需要 |
| 8 | `AccountBinding` 新增 `endpointDid` / `accountType` | 回复外部平台消息的目标地址 |
| 9 | 附件从「拼进文本」改为写入 `content.refs` | 当前是纯 UI 演示态 |
| 10 | `MessageHubState` → `MessageHubViewState`，补齐 drilldown / 布局 / 展开态 | 旧接口无消费点且落后于实现 |
| 11 | `listAllSessions` / `createSessionApiReader` 改为按需分页 | 全量拉取在真实数据量下不可用 |
| 12 | 无 `msg` 的时间线条目由静默丢弃改为占位渲染 | 静默丢消息不可接受 |
| 13 | mock 已有延迟与失败注入；补真实 ok:false / 超时 / 权限失败测试 | mock 失败开关不能验证 RPC 业务结果 |
| 14 | 实体列表区分「无数据」与「过滤无结果」两种空态 | 当前只有后者 |
| 15 | 将 mock owner / binding / origin 接入权威契约；补未归类 UI 分组 | 当前 Session.entityId 必填，未知真实会话仍需可读 |
| 16 | 接入连接自动登记、Agent 手工创建与实体级策略 | 支持无消息的已创建 Session，区分实体存在与会话存在 |
| 17 | mock 已有 tunnel 只读及确认；接入 native / tunnel 真实能力 | 不能由传输方式推导发送和状态编辑权限 |
| 18 | mock 已有 Agent 观察隔离；补服务端授权和 API reader 作用域 | 后端与旧 API reader 仍不满足身份隔离 |
| 19 | 保留记录上下文和完整提交 / delivery / receipt 信息 | 支持已读、请求、逐目标诊断和状态刷新 |
| 20 | 接入独立 Session 生命周期与删除水位 | 单条记录状态不能实现归档 / 恢复 / 彻底删除 |
| 21 | 增加请求处理、对象附件访问及记录 upsert / remove | 覆盖后端已有消息类型与动态变化，验收见 9.4 |

---

## 11. 一句话总结

MessageHub 的 UI DataModel 是一个**三层投影模型**：协议层原样镜像 `msg-center` 的 `MsgObject` 与 session 投影；
UI DataModel 层把扁平的 `session_id` 空间还原成「实体 → 会话」两级结构，并把后端不存在的展示态属性
（标题、置顶、静音、草稿）统一收到 `ui_session` KV；组件层只消费 UI DataModel。
这一层投影还须对齐 owner 作用域、连接绑定、创建策略与读写能力（§3.3 / §5.3）；
这些业务关系由后端契约支撑，不能仅凭 Session ID 形态或 UI 展示 KV 推断。

用户 `post_send` 在消息与 retention 落库前逐个校验附件：当前仍可读的私信/群消息引用可复用；新导入对象必须由原浏览器 token 在 NDM `get_object` 与 `is_object_stored` 同时通过。仅知道 ObjId、查重命中或服务级 NamedStore 存在性不授予发送权。已撤回/不可读群消息不能作为转发授权来源；签名跨 Zone ingress 保持既有验证路径。
