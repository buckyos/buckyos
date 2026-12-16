# HomeStation UI DataModel

- 文档版本：v0.4（2026-11-29，v0.1 按架构 v0.6 重构原型后提炼；v0.2 接入 homestation 服务：§10 映射、§11 devnet；v0.3 按 `notepads/homestation-ui-improve-todo.md` 加入完整编辑与历史、发布协议、长文 / 草稿 / 定时 / @ 提及 / 人物与地点、自己的发表进 Feed、瀑布流；v0.4 按 `notepads/spider-garden-split-todo.md` 加入 AI Thread（SR6）、删掉来源页的 Describe 与订阅意图（SR7）、私人抓取改为引用转发（SH2）；2026-11-30 按 `notepads/ai-topic-goal-pictorial-todo.md` 加入 Thread 的“持续跟进”（HS1）和打开记录）
- 文档类型：UI DataModel 设计文档（WebUI Dev Loop 阶段三产物）
- 模块位置：`src/frame/desktop/src/app/homestation`
- 上游文档：
  - 架构：`design/homestation/BuckyOS HomeStation 架构设计.md` v0.6（§4.4 发表流、§4.5 受众、§5 Feed Object、§8.5 标签过滤、§9 Feed UI、§12–§16 评论与 Head、§17.4 应用能力）
  - PRD：`product/homestation/homestation.md`
  - 任务：`notepads/done/homestation-prototype-v0.6-todo.md`
- 下游用途：`integrate-ui-datamodel-with-backend`

---

## 1. Overview

### 1.1 分层

| 层 | 文件 | 内容 | 边界 |
| --- | --- | --- | --- |
| 协议层 | `protocol/feed.ts` | `FeedObject`、`FeedHead`、`FollowDeclaration`（文件是 SDK 的 `ndn.FileObjectJson`） | 跨节点对象的镜像，字段取自架构 §5.8–§5.11 示例，**不是冻结线格式**；UI 不得往里加私有字段 |
| UI 投影 | `datamodel/types.ts` | `FeedItemView`、`EntryState`、`ReadingEntry`、`PersonalState`、`InteractionStats`、`CandidateEntry` 等 | 由不可变对象 + 本地私有状态组合而成，可随时重算 |
| 输入模型 | `datamodel/inputs.ts` | zod schema：发布、评论、受众、来源输入、过滤规则 | 表单的唯一校验来源，错误消息是 i18n key |
| Store 接口 | `store/types.ts`（`HomeStationStore`） | 异步 API + 同步 peek + 按领域通知 | 组件只依赖这个接口 |
| Mock store | `mock/store.ts`（seed 在 `mock/data.ts`，占位图在 `mock/media.ts`） | 异步 API（300–800ms 延迟）+ 同步 peek | 只在 Mock 运行时且未设开发覆盖时使用 |
| 服务 store | `api/store.ts`、`api/transport.ts` | homestation 服务 kRPC + 本地缓存 + `ui.versions` 轮询 | 映射见 §10 |
| 组件 | 其余 `*.tsx` | 视图 | 只经 store 读写；不直接改 seed |

架构 §5.7 的四层在 UI 中对应为：不可变 Feed Object → `FeedItemView.object`；签名与验证 → `FeedItemView.verification`；入口状态 → `EntryState`；私有应用投影 → `ReadingEntry` / `PersonalState` / `InteractionStats` / `CandidateEntry`。**`isLiked`、计数、推荐理由、本地标签都不在对象上。**

### 1.2 视图

| 视图 | 组件 | 数据来源 |
| --- | --- | --- |
| 待读 Feed（筛选、Topic、搜索、四种阅读模式；读图模式是瀑布流；自己的正文、转发、引用转发也在里面，理由 `own`）；Topic 行先列 AI Thread 的 chip，最后一个 chip 是“＋ AI Thread” | `feed/FeedPage.tsx`、`feed/MasonryFeed.tsx`、`FilterBar.tsx`、`ImmersiveMode.tsx`；视频与动图的唯一播放控制器 `feed/playback.ts` | `listReading`、`listThreads` |
| AI Thread 页（原句可改、状态、删除；列表每条的出处行“来自 <来源> · <命中理由>”、“已更正”、“不相关”） | `thread/ThreadPage.tsx`（页面 `thread {id}`） | `getThread`、`listThread`、`removeThreadItem`、`deleteThread` |
| 持续跟进（交给 Agent 出画报：每天几点出一期 / 有进展就更新同一张、一句补充；之后显示出刊方式、最新一期或上次更新和链接、修改、停止跟进；没有 Agent 时按钮不可用并说明） | `thread/FollowSection.tsx`（Thread 页页头里的一块和它打开的单页） | `setThreadFollow` |
| AI Thread 向导（一句话 → 推荐的关键词 / 排除词 / 来源可勾掉、是否让 Agent 逐条判断、即时命中预览、新建时可一并“交给 Agent 持续跟进” → 建立；改原句时重走一遍） | `thread/ThreadWizard.tsx`（页面 `thread-wizard {threadId?, topic?, follow?}`；持续跟进的选项与 Thread 页共用 `thread/FollowSection.tsx` 的 `FollowFields`） | `draftThread`、`testRule`、`createThread`、`updateThread`、`putRule`、`recommendedTopics`、`setThreadFollow` |
| 一个来源的全部对象（「Agent 浏览器」源站列表点一行进来；Inbox 加各待读列表，新的在前；卡片上一行“在待读动态流和 <Thread> 里” / “只在 Inbox 里”；加载更多） | `source/SourceFeedsPage.tsx`（页面 `source {source}`） | `listSourceItems` |
| 首次初始化：从推荐话题开始（空 Feed 下方；第一次有 Spider 对象时在 Feed 顶部，可关掉） | `thread/ThreadStarter.tsx` | `recommendedTopics`、`peekSyncStatus().spider` |
| 内容详情 + 评论区（长文阅读器 `article/ArticleReader.tsx`；旧版本评论标“针对第 n 版”） | `detail/ItemDetail.tsx`、`detail/CommentSection.tsx` | `getWrappedBody`、`listComments`、`peekCard`、`listVersions` |
| 编辑历史（版本列表、任意两版对比） | `detail/VersionHistory.tsx`（页面 `versions`） | `listVersions`、`getItem` |
| 发布协议（全文、首次进入的同意页 / 对话框、发表前的检查） | `terms/TermsPage.tsx`、`terms/TermsGate.tsx`、`terms/useTerms.ts`（页面 `terms`） | `peekTerms`、`acceptTerms` |
| 草稿箱（草稿、定时、失败） | `drafts/DraftsPage.tsx`（页面 `drafts`） | `listDrafts`、`saveDraft`、`publishDraft`、`deleteDraft` |
| 提到我的 | `mentions/MentionsPage.tsx`（页面 `mentions`） | `listMentions` |
| 我的发表（发表 / 投递状态、编辑、撤回、调整受众、Head 调试面板） | `publish/MyPublications.tsx` | `listPublished(owner, { reader: owner, kind })`、`listChanges` |
| 我的主页 + 以访客身份预览 | `PublicProfileView.tsx` | `getProfile`、`listPublished(owner, { reader })` |
| 门户 `/homestation/<user>`、`/homestation/<user>/<key>`、`/homestation/~zone`；`www.`/`homestation.` 短域名的 `/`（默认发表流） | `HomeStationPortalRoute.tsx`、`links.ts` | 只读的门户 store（`api/portalStore.ts`，`portal.*`），读者是登录用户或匿名；Mock 下由 `mock/portal.ts` 以匿名读种子数据 |
| 关注补看 | `candidates/FollowedCandidates.tsx` | `listFollowedCandidates`、`openCandidate` |
| 收藏 / 稍后再看 | `saved/SavedList.tsx` | `listSaved` |
| 来源（关注、粘贴网址；没有 Describe） | `source/SourceManager.tsx` | `listSources`、`resolveSourceInput`、`follow`、`unfollow`、`pauseSource` |
| 过滤与不看 | `prefs/FeedPreferences.tsx` | `setMuteRule`、`setFilterRule`、`setDefaultAudience` |
| 发布（桌面图标栏 / 手机底栏的“+”、Feed 顶部的发帖行打开整页编辑器；Context 列保留快速发布；有写权限时可勾选“同时发布到 Zone 主页”）；同一编辑器的编辑模式（页面 `publish {edit}`）、长文模式（`article/ArticleEditor.tsx`，封面模板 `covers/`）、草稿（`publish {draftId}`，自动保存）、其他 App 分享来的内容（`publish {share}`：第一个链接做卡片，其余文字做正文，文件做附件；发布或排定后报告 `done`，没发布就离开报告 `canceled`）、定时、粘贴拖放、@ 提及（`ui/MentionTextarea.tsx`）、人物 / 地点 / 状态、附加 AI 工作区（`publish/aiws/`） | `publish/PublishPage.tsx`、`publish/PublishComposer.tsx` | `publish`、`retryPublish`、`editEntry`、`saveDraft`、`getDraft`、`uploadAttachment`、`fetchLinkPreview`、`peekHome`、`peekPeople` |
| 桌面图标栏（首页 / 搜索 / 发布 / 补看 / 我的主页，其余页面在“更多”菜单，Topic 在 Feed 的筛选行）、Context 第二列（默认关闭，可手动展开）、手机底部五栏（首页 / 搜索 / 发布 / 补看 / 我）与“我”页 | `NavRail.tsx`、`InfoPanel.tsx`、`MePage.tsx` | `peekSyncStatus`、`peekTopics`、`peekReadingSummary` |

---

## 2. 协议层（`protocol/feed.ts`）

```ts
type ObjId = string; type Did = string; type EntryUrl = string
type CommentType = 'text' | 'like' | 'bookmark' | 'repost' | 'quote'
type ContentType = 'text' | 'image' | 'video' | 'audio' | 'article' | 'link' | 'product'

interface FeedObject {
  kind: 'post' | 'comment'
  comment_type?: CommentType
  publisher: Did
  iat: number                    // Unix 秒，只用于展示
  entry?: EntryUrl               // 可变入口；缺省 = 终态对象
  content?: { type: ContentType; text?; title?; summary?; cover?: ObjId; media?: { object: ObjId; alt? }[]; user_status?: { preset?; text? } }
  wraps?: ObjId                  // 包裹形态；长文包裹 cydir（index.md + images/<name>）
  references?: { relation: 'comment_on'; object_id: ObjId }[]
  tags?: string[]                // 作者标签；`person:<名字>`、`place:<地名>` 带维度前缀，其余是话题（上限：话题 16、人物 16、地点 4，每个 ≤64 字）
  mentions?: { dids: Did[] }     // @ 提及（MsgObject 的 MsgMentions，不带 all），通知只看它
  source?: { kind: 'web' | 'rss' | 'platform'; original_url; original_author?; captured_at_ms }
  link?: string                  // 跳转目标，不是内容引用
  publication_category?: 'work' | 'product'
  base_on?: ObjId
}
interface FeedHead { kind: 'feed_head'; entry: EntryUrl; seq: number; state: 'active' | 'withdrawn'; current?: ObjId; updated_at_ms: number }
```

- 媒体只以 ObjId 引用；mime、尺寸、时长是 `cyfile` 的常用 meta，在 `ndn.FileObjectJson` 的顶层。UI 通过 `media.ts` 把 ObjId 解析成地址：服务 store 下是同源 `/home/<user>/objects/<ObjId>/content?access=<session token>`，Mock 下是 `mock/media.ts` 生成的 SVG 占位图；图片详情把 `homestation-file` 源注册给 `ContentPreview`（服务 store 下取回该地址的 blob）。
- 帖子的图片和附件用 `card/mediaViewer.tsx` 的 `useMediaViewer` 打开：电脑上是窗口的大对话框；手机窗口里是全屏对话框，作为窗口的一页铺满窗口、接管标题行（当前文件名、“第几个 / 共几个”，返回关闭；`components/PhonePreview.tsx`）。手机上帖子详情的图片按 Feed 的样子排（`MediaGrid`），点开进同一个查看页。沉浸式模式在手机上从标题行下方开始，没有自己的关闭按钮，用标题行的返回离开。
- URL 只出现在 `link` 与 `source.original_url`。
- `tagDimension / tagValue / dimensionTag / tagsOf` 处理带前缀的标签；卡片头部第二行“时间 · 地点 · 人物”取第一个 `place:` 与全部 `person:`。
- `content.user_status` 是这条动态带的状态，卡片显示它而不是发表者现在的状态。
- `commentTarget(object)`：转发／引用转发的目标是 `wraps`，其他评论是 `references` 中的 `comment_on`。
- 入口：正文与评论 `https://<zone>/home/<user>/feed/@/<key>`，公开互动 `https://<zone>/home/<user>/reactions/@/<互动键摘要>`，商品可用内容 DID（seed：`did:bns:echoes-of-the-void`）。

---

## 3. UI 投影（`datamodel/types.ts`）

### 3.1 卡片

```ts
interface CardView {
  item: FeedItemView
  reading?: ReadingEntry          // 仅所有者，且条目在待读列表中
  personal?: PersonalState        // 仅所有者
  stats?: InteractionStats        // 本地合并视图
  resources: ResourceState        // 'local' | 'reachable' | 'preparing' | 'unavailable'
  canRepost: boolean
  repostBlockedReason?: 'restricted' | 'private_capture' | 'withdrawn' | 'not_visible' | 'reaction'
  sharedAs?: ObjId                // 私人抓取已分享后对应的发表
}

interface FeedItemView {
  objId: ObjId
  object: FeedObject
  contentType: ContentType | 'comment' | 'reaction'
  publisher: IdentityView         // 签名者：{ did, name, kind, hue, avatar? }，avatar 来自主人的 Message Center 联系人（含本人），无则以 hue 首字显示
  originalAuthor?: string         // source.original_author
  capturedFrom?: string           // source.original_url 的主机名
  isCapture: boolean
  isPrivateCapture: boolean       // 本地候选，无入口，只对所有者可见
  verification: 'verified' | 'unverified' | 'wrapper_only'
  entry?: EntryState
  audience: { spec: AudienceSpec; restricted: boolean }
  media: ResolvedMedia[]; cover?: ResolvedMedia; wrappedFile?: ndn.FileObjectJson
  embedded?: { relation: 'repost' | 'quote' | 'comment_on' | 'wraps'; visibility: 'visible' | 'not_visible' | 'withdrawn' | 'missing'; item?: FeedItemView }
  category?: 'work' | 'product'
  createdAt: number               // iat * 1000
  isOwn: boolean
}

interface EntryState {
  entry: EntryUrl; seq: number
  state: 'active' | 'withdrawn' | 'conflict'
  currentObjId?: ObjId
  isLatest: boolean               // 当前看到的 objId 是否就是 Head 指向的版本
  version: number; versionCount: number
}
```

展示规则：

- 头部显示签名者与验证结果；私人抓取显示来源站点，副行“由你的 Spider 抓取 · 原作者 X”；他人分享的抓取副行“由 Bob 分享 · 抓取自 host · 原作者 X”。
- `embedded.visibility = 'not_visible'` 显示“原文不可见”，`withdrawn` 显示“原文已撤回”。
- `entry.isLatest = false` 显示“已更新 · 查看最新”，互动仍绑定在看到的版本上；`state = 'withdrawn'` 时 Feed、收藏中显示撤回占位。
- 受限条目（`audience.restricted`）显示受众标记；他人内容只显示档位（好友可见等），自己的内容显示完整受众。

### 3.2 待读条目、标签与过滤

```ts
interface ReadingEntry {
  objId: ObjId
  admittedAt: number
  reason: { code: 'followed' | 'friend' | 'topic' | 'subscription' | 'collector' | 'rule' | 'own'; text: string; refs: { kind: 'source' | 'topic' | 'rule' | 'collector' | 'thread'; id: string; label: string }[] }
  effectiveTags: EffectiveTag[]
  resources: ResourceState
  filteredBy: string[]            // 命中的过滤规则 id；非空时默认隐藏
  topics: string[]                // 按有效标签映射的本地 Topic
}
interface EffectiveTag {
  tag: string; label: string
  source: 'author' | 'model' | 'user'
  status: 'declared' | 'inferred' | 'confirmed'
  scope: 'whole_content' | 'part'
  confidence?: number; basis?: string; classifierRevision?: string
}
interface FilterRule { id; enabled; conditions: ('ai_full' | 'ai_assisted' | 'low_quality')[]; acceptInferred: boolean; minConfidence: number; unknown: 'show' | 'hide' }
type MuteRule = { kind: 'person'; did; name } | { kind: 'group'; groupId; name }
```

- 有效标签 = 作者标签（`declared`）+ 模型推断（`inferred`）+ 用户修正（`remove` / `confirm` / `to_assisted`）。作者标签永远不被改写。
- 规则命中：规则内所有条件都成立。模型推断只有在 `acceptInferred` 且 `confidence ≥ minConfidence` 时成立；条目未分类（`classified = false`）且缺少该标签时按 `unknown` 处理。
- 推荐理由的展示文案由 UI 按 `code` + `refs` 做 i18n；`text` 是推荐服务的说明，在“为什么推荐”中原样展示。
- “不看”按直接发表者（含其评论和转发）过滤，同时作用于待读与关注补看；不改关注与好友关系。

### 3.3 个人状态与统计

```ts
interface InteractionFlag { on: boolean; visibility: 'public' | 'author_only' | 'private'; delivery: 'none' | 'delivering' | 'delivered' | 'partially_failed'; entry?: EntryUrl; seq?: number }
interface PersonalState { like: InteractionFlag; bookmark: InteractionFlag; repost: InteractionFlag; readLater: boolean; dislike: boolean }
interface InteractionStats {
  view: 'local' | 'author' | `collector:${string}`
  asOf: number; sync: 'synced' | 'syncing' | 'partial'
  textComments: number; likes: number; reposts: number; quotes: number
  claimed?: { likes?: number; source: string }   // 作者自报，只能标为“作者声明”
}
```

- 点赞默认 `public`；目标受限时为 `author_only`（入口受众 = 原作者）。首次公开点赞前弹出“点赞是公开的”。
- 收藏默认 `private`，不产生入口；“公开收藏”时签发互动键入口的 Head，改回私有时签发撤回 Head，本地收藏保留。
- 稍后再看、点踩只在本地（点踩语义待确认，见 §8）。
- 统计按视图从互动记录派生：同一发表者对同一目标的点赞／转发／收藏至多计一次，撤回的不计。评论数默认只算正文评论。

### 3.4 评论

```ts
interface CommentView {
  objId: ObjId; item: FeedItemView; commentType: CommentType
  targetObjId: ObjId
  onOldVersion: boolean; targetVersion: number   // 针对同一入口的旧版本
  sourcePaths: { kind: 'author_list' | 'collector' | 'push' | 'participant'; label: string }[]
  listedByAuthor: boolean; listedByCollector: boolean
}
```

- `listComments(objId, { view, type })` 返回该入口内**当前版本及更早版本**的记录；旧版本的单独分组并标“针对旧版本”。
- 本地合并视图中 `listedByAuthor = false` 只能表述为“作者视图当前未列出”。
- 评论受限内容时，评论的受众固定为原作者：出现在“我的发表”（标“不出现在你的公开主页”），不出现在任何访客读取中。

### 3.5 发表流、发布任务与 Head

```ts
type AudienceSpec = { kind: 'public' } | { kind: 'followers' } | { kind: 'friends' } | { kind: 'group'; groupId } | { kind: 'dids'; dids: Did[] }
type ReaderIdentity = { kind: 'owner' } | { kind: 'anonymous' } | { kind: 'did'; did: Did }
interface PublishedEntryView { entry; objId?; head: EntryState; audience; task?: PublishTask; kind: 'post' | 'comment' | 'repost' | 'quote' | 'like' | 'bookmark'; publishedAt }
interface PublishTask { key: string; stage: 'uploading' | 'failed' | 'published'; entry?; objId?; delivery?: { state: 'delivering' | 'delivered' | 'partially_failed'; delivered; total }; error?; createdAt; scheduledAt?; delayed? }
interface VersionInfo { objId; version: number; iat: number; held: boolean; current: boolean; hidden?: boolean }
interface DraftView { id; mode: 'post' | 'article'; input: PublishInput; createdAt; updatedAt; scheduleAt?; state: 'draft' | 'scheduled' | 'failed'; error?; publishKey }
interface MentionItem { objId; at; from: Did }
interface TermsAcceptance { version: number; acceptedAt: number }
interface StreamChange { cursor: number; entry; seq; state; current?; kind: 'head' | 'audience'; at }
```

- 受众不写入对象，存在入口上；`listPublished` 按读者身份过滤：匿名只得公开；关注者得公开 + 关注者；好友另得好友与所在分组的条目；指定 DID 只给名单。所有者看到全部（含已撤回）。
- 访客读取不含已撤回条目，也不含点赞／公开收藏（“我的发表”里才有）。
- 每次点赞、取消、转发、取消、公开收藏、编辑、撤回都在对应入口签发 `seq + 1` 的 Head，并追加一条发表流级变化（`StreamChange.cursor`）。调整受众不产生 Head，只记一条 `kind: 'audience'` 的变化。“我的发表”的 Head 调试面板展示两者。
- 发布幂等：`publish(input, key)` 对同一 `key` 只会产生一条发表；失败（`stage: 'failed'`）不显示为成功，`retryPublish(key)` 复用同一 key。自己的正文、转发、引用转发按发布时间合入待读列表（理由 `own`，不计未读和补看，不受过滤规则、不看与推荐评价影响；评论、点赞、公开收藏不进），推翻 v0.6 的“不插入待读列表”。
- 编辑（`editEntry`）在同一入口发表新版本：`publicHistory` 为真时新版本 `base_on` 上一版；为假时不写 `base_on`，被替换的版本只有作者自己还能读（`VersionInfo.hidden`），已被取走的副本收不回。评论和引用转发仍用 `editPost(entry, text)` 改文字。
- 草稿存在服务端，引用的附件在草稿存在期间一直绑定；定时草稿到点用自己的 `publishKey` 发布，晚于计划 1 分钟以上的任务标 `delayed`。
- 发布协议只在界面上把关：`peekTerms()` 为空或版本低于 `TERMS_VERSION` 时，发表、评论、点赞、公开收藏、转发、引用之前先同意；服务端不拒绝。

### 3.6 关注补看、来源

```ts
interface CandidateEntry { objId; selection: 'unscreened' | 'not_selected' | 'preparing'; sourcePaths: { transport: 'pull' | 'push'; label }[]; arrivedAt; firstAdmittedAt: number | null; openedAt: number | null; resources }
interface SourceView { id; name; kind: 'person' | 'rss' | 'website'; did?; url?; basis: ('active' | 'friend')[]; notify: 'acknowledged' | 'unsupported' | 'retrying' | 'pending'; lastSuccessAt?; lastError?: { at; reason }; paused; credibility?; updateMode? }
```

- 关注补看 = 候选中 `firstAdmittedAt === null`、未撤回、可读、未被“不看”和过滤规则命中的条目；默认排除 `openedAt !== null`（读过的），可勾选“包括已读过的”。
- `openCandidate` 按需准备资源，可能失败（seed 中 Alice 的长文第一次失败）。
- 只有好友依据（`basis = ['friend']`）的来源不能单独取消订阅，界面引导改用“不看”。暂停采集与取消订阅是两个操作。
- 来源页的“Describe”（自然语言订阅意图、`channel` 来源）已删掉（SR7）：想按一句话找内容，用 AI Thread。Topic chip 仍是默认 Feed 的订阅加分。

### 3.7 筛选规则与 AI Thread（`notepads/spider-garden-split-todo.md` §3.7、§3.12 K6–K8）

这几个类型照搬 §3.12 的线格式（snake_case），不在 UI 里改名。

```ts
interface RuleWhen { sources?; publishers?; tags_all?; tags_any?; keywords_any?; exclude_keywords?; within_days? }
interface ListRule { id; list: 'feed' | 'th-…'; when: RuleWhen; scan?: { criterion } | null; by: 'wizard' | 'agent' | 'user'; rev; updated_at }
interface RuleDraft { id?; list?; when; scan? }                         // rules.test / threads.create / rules.put 送的
interface RuleTestResult { hits: { obj_id; title; source; why; pending? }[]; total; need_scan }   // pending：满足 when、等扫描
interface Thread { id: 'th-…'; name; query; created_at; updated_at; follow: ThreadFollow | null }
interface ThreadFollow { mode: 'issue' | 'living'; template; kind: 'reading' | 'work' | 'private'; schedule?: { cron; timezone }; prefs?; paper?: { workspace_id; folder }; last?: { at; key; canvas_id; url?; title? }; since }   // 协议 §5.13
interface ThreadSummary extends Thread { counts: { items; pending_scan }; keyword_only }
interface ThreadDetail { thread; rules: ListRule[]; counts; keyword_only }
interface ThreadDraft { name; query; keywords; exclude_keywords; sources: { id; title; from: 'spider' | 'homestation' }[]; criterion: string | null; model; preview: RuleTestResult }
interface RecommendedTopic { id; title: string | Record<lang, string>; lang; keywords: string[] | Record<lang, string[]>; sources: (string | { id; title })[] }   // 推荐清单 K15 原样，界面只用 title
interface ReadingMeta { why?; rule?; corrected_from?; source?; admitted_at?; opened_at? }       // reading.list 的 meta[objId]
interface ThreadPage extends ReadingPage { meta: Record<ObjId, ReadingMeta> }
```

- **Thread 的列表名就是它的 id**（`th-…`），`listThread(id)` 发 `reading.list {list: id}`。
- **向导**：一句话 → `threads.draft {query, lang}`（推荐话题走 `{topic, lang}`，`lang` 是界面语言）→ 关键词、排除词、来源都是可勾掉的 chip，可以加关键词；有 `criterion` 时多一个“让 Agent 逐条判断”（默认勾上），`criterion` 为 `null`（没有 Agent）时只按关键词，注明“只按关键词匹配”。至少要留一个关键词或来源。
- **即时预览**：改了选择 400 ms 后对改过的规则（`when`，勾了 Agent 判断时带 `scan`；`list` 是这个 Thread，还没建立时送 `feed`，因为服务端的 `list` 必填；改原句时还带原规则的 `id`）调 `rules.test`。`need_scan > 0` 时文案是“现在能找到 n 条，其中 m 条要等 Agent 逐条判断”，等扫描的条目标“等 Agent 判断”（`pending`）。底部操作栏同时显示“现在能找到 n 条”（手机上预览在屏幕外时也看得到）。
- **建立**：`threads.create {query, name?, rule: {when, scan?}}`，然后换成 Thread 页（导航栈变成 Feed → Thread）。**改原句**从 Thread 页进向导（`threadId`）：原句预填，下一步重新 `threads.draft`；保存时 `threads.update {id, name, query}`，再 `rules.put` 改它由向导建的那条规则（`by: 'wizard'`，没有就取第一条；没有规则时新建一条），名字保留原来的。
- **Thread 页**：原句（铅笔进向导）、“找到 n 条”（`counts.items`）、“还有 n 条等 Agent 判断”（`counts.pending_scan`，`keyword_only` 时不显示，改为“只按关键词匹配”）、规则里的关键词、删除（确认后 `threads.delete`，回到 Feed）。卡片的出处行“来自 <来源名> · <命中理由>”沿用 `hs-provenance`：来源名取 `meta.source`，没有时私人抓取用抓取站点的主机名、其他用发布者；理由是 `meta.why`。`meta.corrected_from` 有值时多一个“已更正”，点开显示并可复制前一版的 ObjId。“不相关”先在本地移出，再 `threads.remove_item`。空列表显示“已有内容里没找到，新内容到了会出现在这里”。
- **首次初始化**：还没有 Thread 时，空 Feed 下方是推荐话题（`threads.recommended`）加“自己写一句”；Feed 不空、但 Inbox 里已有 Spider 对象（`syncStatus.spider > 0`）时，Feed 顶部是同样的一块，可以关掉（记在本机 `localStorage`，每个主人一个键）。选一个话题就进向导的第二步。
- **持续跟进**（画报单 HS1）：Thread 页页头的状态行下面。
  - 没跟进时是“持续跟进”按钮和一句说明；`keyword_only`（主人没有 Agent）时按钮不可用，说明改为“要先在‘用户与 Agent’里添加 Agent”。
  - 按钮打开一张单页（桌面是对话框，手机是底部单页）：选模板就是选模式——“每天出一期”（`morning`，`issue`，选时刻，时区取浏览器的，生成 `M H * * *`）或“有进展就更新同一张”（`season`，`living`）；`kind` 由模板决定（两者都是 `reading`）；一句补充偏好（至多 500 字）。保存写 `threads.set_follow {id, follow}`。
  - 跟进中显示出刊方式（“每天 7:00 出一期”；时区和浏览器不同时注明时区；cron 不是每天一次时原样显示）、补充偏好、`follow.last`（“最新一期 / 上次更新 · 时间”，有 `url` 就是新标签页打开的链接，标题缺省“无标题”）或“还没有出刊”、“修改”、“停止跟进”（确认后 `threads.set_follow {id, follow: null}`，说明已有的画报保留）。跟进中而 `keyword_only` 时提示现在没有 Agent。
  - 修改时整个替换：原样带回 `paper`、`last`；时区沿用原来的；Agent 设的 cron 只改分和时，后三段保留（单页注明），分或时不是单个数字的 cron 保存后改成每天一次（单页注明）。
- **打开记录**：主人打开条目详情时 `markOpened` → `reading.opened {obj_id}`（只记第一次），HomeStation Goal 据此知道哪些还没看过。
- **路由**：Thread 页和向导与其他页面一样只在应用内的导航栈里，没有 URL（应用内页面都没有 URL，只有门户有）。图标栏和底栏把它们算在“首页”下；向导页在手机上不显示底栏（同发布页）。
- **启动参数**（`launch.ts`，Agent 浏览器产品调整 BK3、BK4）：`{source: {kind, id, title?}}` 打开 Feed → 来源页（`openHomeStationSource`）；`{newThread: {follow: true}}` 打开 Feed → 向导，“交给 Agent 持续跟进”已勾上并展开（`openHomeStationNewThread`，Agent 浏览器的“添加画报”）。建立时先 `threads.create` 再 `threads.set_follow`，后一步失败时 Thread 照样建好并提示到它的页面上再按“持续跟进”。独立页面的地址（`launchPath.ts`）：`/homestation/?source=<id>&source_kind=<kind>&title=<title>`、`/homestation/?new=thread&follow=1`；没有 `/?homestation=` 形式的 Desktop 链接。

---

## 4. 输入模型（`datamodel/inputs.ts`）

| schema | 用途 | 约束 |
| --- | --- | --- |
| `audienceSchema` | 发布、引用转发、调整受众、默认受众 | 五档；`group` 需 `groupId`；`dids` 至少 1 个，格式 `did:<method>:…`，最多 20 |
| `publishInputSchema` | 发布面板、快速发布、编辑（`EditInput` = 去掉受众与 Zone 主页） | 文字 ≤2000；附件 ≤9，必须全部 `uploaded` 且有 ObjId；视频、语音各至多 1；文字、附件、链接卡片、长文至少一项；另有 `article`、`cover`、`tags`（`tagsSchema`）、`mentions`（≤20 个 DID）、`userStatus`、`category` |
| `articleInputSchema` | 长文 | 标题 1–120；摘要 ≤280；Markdown ≤200 000；图片 ≤64，正文以 `images/<name>` 引用 |
| `tagsSchema` | 话题、人物、地点 | 按维度：话题 16、人物 16、地点 4；每个 ≤64 字 |
| `userStatusSchema` | 这条动态的状态 | 文字 ≤40 |
| `linkCardSchema` | 从 URL 导入链接卡片、AI 工作区作品卡片 | http(s) URL；标题 1–120；摘要 ≤280；`cover`（预览图 `cyfile`） |
| `commentInputSchema` | 评论、改评论文字 | 1–1000 |
| `sourceInputSchema` | 来源输入 | `follow` ≥2 字符；`url` 为 http(s) |
| `filterRuleInputSchema` | 过滤规则编辑 | 至少 1 个条件；阈值 0.5–0.99；`unknown` 为 show／hide |

样本：

```ts
// 合法
{ text: 'Saturday trail plan', attachments: [], link: null, audience: { kind: 'group', groupId: 'group-hiking' } }
// 非法 → homestation.validation.empty
{ text: '', attachments: [], link: null, audience: { kind: 'public' } }
// 非法 → homestation.validation.uploadPending
{ text: '', attachments: [{ id: 'a1', kind: 'image', name: 'x.png', status: 'uploading' }], link: null, audience: { kind: 'public' } }
// 非法 → homestation.validation.didFormat
{ text: 'hi', attachments: [], link: null, audience: { kind: 'dids', dids: ['alice'] } }
```

默认值：受众取 `peekSettings().defaultAudience`（临时为公开，待确认）。

---

## 5. 状态模型

| 视图 | 加载 | 空 | 错误 | 进度 |
| --- | --- | --- | --- | --- |
| 待读 Feed | 骨架卡片 | 区分“列表为空 / 视图为空 / 搜索无结果” | 错误 + 重试 | 加载更多；隐藏数量提示 |
| 详情正文（长文） | “按对象 ID 获取正文…” | — | 不可用 + 重试 | 准备中 + 再检查 |
| 评论区 | 骨架 | “这个视图里还没有内容” | 错误 + 重试 | 收录者视图标“部分同步” |
| 我的发表 | 骨架 | 分类为空 | 错误 + 重试 | 上传中 / 投递 n/m / 部分失败 + 重试 |
| 关注补看 | 骨架 | “没有需要补看的内容” | 错误 + 重试 | 打开时“准备中…”，失败“资源暂时不可用 + 重试” |
| 主页 / 访客 | 骨架 | “这位读者在这里看不到内容” | 错误 + 重试 | — |
| 视频 / 语音资源 | — | — | 不可用 + 重试 | 准备中（不显示播放和时长） |

Mock 场景（URL `?scenario=`，可逗号组合）：`empty`（待读、候选、自己的正文 / 转发 / 引用转发与草稿为空，没有 Thread 和 Spider 对象：首次初始化）、`error`（每个列表接口第一次调用失败）、`publish-fail`（第一次发布失败）、`terms`（还没同意发布协议；默认视为已同意）、`no-threads`（Inbox 里有 Spider 对象、还没有 Thread：Feed 顶部的首次初始化）、`keyword-only`（主人没有 Agent：`keyword_only`，向导不给判定标准）、`followed`（种子 Thread 已交给 Agent：每天 7:00 出一期，有补充偏好、画报位置和带链接的最新一期）。

---

## 6. 分页、游标与查询

- 列表统一用不透明游标（上一页最后一项的稳定 id，不是数组下标）。待读、候选每页 8 条，发表流每页 10 条。前端用 SWR infinite 缓存每个视图的页面。
- 待读查询 `ReadingQuery = { filter, topicId, search, showFiltered }`；视图键是它的序列化（`feed/useReadingList.ts`）。搜索在整个视图范围内执行（store 在全量上过滤），不是只搜已加载的页。
- 每个视图记住自己的滚动锚点（首个可见条目 id + 偏移，附 5 个后备 id）。切换视图、从详情返回、列表因规则变化重算时都按锚点恢复（`feed/useScrollMemory.ts`）。
- 沉浸式模式读取同一个视图键，因此保留筛选、Topic 与搜索。
- Store 写操作按领域（`reading`、`candidates`、`published`、`comments`、`saved`、`sources`、`prefs`、`profile`、`drafts`、`mentions`、`threads`）通知，列表据此在原地重新验证（Thread 的 chip、页面和列表在 `threads` 和 `reading` 变化时都重取）；卡片通过 `peekCard` 同步读取，点赞等操作立即反映（投递状态随后从 `delivering` 变为 `delivered`）。

---

## 7. 字段稳定性

| 字段 | 稳定性 | 说明 |
| --- | --- | --- |
| `objId`、`FeedObject.*` | Volatile | 跟随架构 §21 的线格式决定；`kind`/`comment_type`/`entry`/`wraps`/`references` 的语义稳定 |
| `EntryState.seq/state/currentObjId` | Frozen（语义） | Head 单调序号与撤回语义是协议核心 |
| `AudienceSpec` | Extensible | 受众枚举最终形式待定（§21） |
| `ReadingEntry.reason`、`effectiveTags`、`filteredBy` | Extensible | 推荐与评价服务可新增 code／来源 |
| `PersonalState` | Frozen | 默认可见性（点赞公开、收藏私有）已拍板 |
| `InteractionStats` | Extensible | 视图键、同步状态可增加 |
| `PublishTask` | Extensible | 投递阶段可能细分 |
| `SourceView.updateMode`、`credibility` | Volatile | mock 文案，接后端时替换为结构化字段 |
| `CandidateEntry.selection` | Extensible | 可能增加淘汰、过滤原因 |

---

## 8. 待确认（TODO §13，代码中以“待确认”注释标出）

| 事项 | 临时做法 | 位置 |
| --- | --- | --- |
| 正文、评论、转发的默认受众 | 公开，可在“过滤与不看”页修改 | `mock/data.ts` settings、`prefs/FeedPreferences.tsx` |
| 点踩语义 | 仅本地反馈，不发表、不计数，UI 注明 | `mock/store.ts` `setDislike`、`card/ActionBar.tsx` |
| 移动端是否改为 PRD 底部五栏 | 保留顶栏 + 发布按钮，新页面入口集中在“我”页 | `HomeStationView.tsx` |

---

## 9. Mock 数据契约（`mock/data.ts`）

| 情形 | seed |
| --- | --- |
| 文字 / 多图 / 视频（包裹）/ 语音 / 长文（包裹 markdown）/ 作品链接卡片 / 商品（DID 入口） | Alice 的 DID 模块动态、Sarah 的卡片设计三图、Bob 的教程视频、Bob 的徒步语音、Alice 的长文、Sarah 的作品集、David 的游戏商品 |
| 私人抓取（只在待读）／已分享的抓取 | TechCrunch GPT-5 快照等私人抓取；Bob 分享的 example.org 园艺指南；我分享的 Bloomberg 文章 |
| 普通转发、引用转发、好友评论卡 | Bob 转发 Foodie 的拉面；Sarah 引用转发 Alice 长文；Bob 评论 Alice 长文 |
| 已更新入口（v1→v2，旧版本有评论）、已撤回入口 | Alice 的 DID 模块动态；Bob 的金门大桥照片（我曾收藏） |
| 好友可见动态、对它的评论、他人包裹的受限 ObjId | Alice 的家庭烧烤（我的评论受众 = Alice）；Bob 引用了 David 的好友可见试玩贴（我看到“原文不可见”） |
| 资源四态 | Bob 教程 local、Alice 演示 reachable、David devlog preparing、David boss 战 unavailable |
| 疑似 AI 生成（本地推断）、被过滤 | Show HN（0.62，显示标签）；AI Daily Digest（0.86，被默认规则隐藏）；r/programming（AI 辅助 + 低质量，第二条规则默认关闭） |
| 关注未入列候选三态 | Alice 咖啡笔记（未筛选）、Sarah 配色（未选中）、David 配乐（准备中）、Alice 解析器长文（首次打开失败）、Sarah 字体（已读） |
| 我的发表 | 已发表 5/5、投递中 3/5、部分失败 4/6；关注者、好友、分组、指定 DID 受众各一条 |
| 作者自报 1.2K、本地验证 37 | David 的游戏商品 |
| 来源 | Alice（好友 + 主动）、Bob（仅好友派生）、Sarah（主动）、David（通知重试中）、RSS（不支持通知）、暂停的 r/programming、出错的 Hacker News 和 511 |
| Spider 对象（Inbox，`mock/data.ts` 的 `inbox`） | Yahoo!ニュース、NHKニュース、Hacker News 的 9 篇私人抓取（有正文 Markdown）；Rapidus 收益目标的一次更正（v2 `base_on` v1，v1 不再列出） |
| AI Thread（`mock/threads.ts`） | “Japan’s chip industry”：向导的规则（关键词 + Yahoo/NHK + 判定标准）和 Agent 加的“Rapidus”关键词规则；找到 3 条（关键词命中两条、其中一条“已更正”，扫描命中一条），2 条等 Agent 判断，熊本拉面店被扫描判为不符合；`keyword-only` 下只有关键词规则，找到 6 条。推荐话题是 K15 清单的 tech、japan。规则的机械匹配、回填、负例都在 mock 里按 K6 做 |

| UI 改进补充（TODO §8） | Bob 的东峰日出（`place:Mount Tamalpais`、`person:Sarah Kim`、状态“Hiking”）；Sarah 的工作室延时视频（没有封面，竖屏）；Alice 的阳台花园长文（cydir 带两张图和封面）；一条提到我的好友动态；两份草稿（一份定时在约 20 小时后）；我的徒步计划是晚发的定时发布（`delayed`） |

读者身份：关注者预览 = Sarah Kim（`did:bns:sarah`），好友预览 = Bob Zhang（`did:bns:bob`，属于“Hiking buddies”分组）。

---

## 10. KRPC 映射说明

Store 的选择（`store/createStore.ts`）：设置了开发覆盖（见 §11）或不在 Mock 运行时（`isMockRuntime()` 为 false）时用服务 store，否则用 Mock store（`?scenario=` 只对 Mock 生效）。服务 store 经 `buckyos.getServiceRpcClient('homestation')` 走 `/kapi/homestation`，上传与媒体用 SDK 的 session token；开发覆盖下直接发 kRPC（`{method, params, sys: [seq, token]}`）。

`HomeStationStoreProvider`（`store/HomeStationStoreProvider.tsx`）在视图挂载时调用 `connect()`：服务 store 先取 `ui.bootstrap`（加载中/失败时显示加载或重试），之后每 3 秒取 `ui.versions`（页面隐藏时暂停，重新可见时立即取一次），变化的领域触发 `onDomains` 重新验证（`evaluation` 视为 `reading`），并刷新 bootstrap（reading、candidates、sources、prefs）、待读摘要、Head 调试数据和已挂载的所有者卡片（published、comments、saved）。写操作完成后同样按领域通知。

| Store | kRPC / HTTP | 说明 |
| --- | --- | --- |
| `connect`；`peekIdentity`、`peekSettings`、`peekGroups`、`peekMuteRules`、`peekFilterRules`、`peekTopics`、`peekSyncStatus`、`peekHiddenSummary`、`peekCollector`、`peekPreviewReaders`、`peekMuteCandidates`、`owner` | `ui.bootstrap` | `peekCollector` 取 `settings.collectors[0]`，评论区收录者视图键为 `collector:<DID>`；`peekPreviewReaders` 的“关注者”取 `followers` 中第一个不是好友的人（没有则取第一个），“好友”取 `friends[0]`，没有时隐藏该预览项；`peekMuteCandidates` = `friends` + `following` + `identities` 中的个人 |
| 变化跟踪 | `ui.versions` | 每 3 秒 |
| `peekReadingSummary` | `reading.summary {query}` | 按查询缓存，变化后重取 |
| `peekEntries`（Head 调试） | `published.entries` | |
| `peekCard`、`watchCard` | `item.cards {objIds, reader}` | 缓存主要来自列表响应的 `cards`；未命中时按读者补取 |
| `listReading` | `reading.list {query, cursor, limit: 8}` | |
| `listFollowedCandidates` | `candidates.list {cursor, includeRead, limit: 8}` | |
| `openCandidate` | `candidates.open {objId}` | |
| `listPublished` | `published.list {owner, reader, kind?, cursor, limit: 10}` | 不传 `kind` 即主页的 feed 种类；`owner` 不是自己时由服务读取对方 HomeStation，读者为他人时只能按匿名近似，返回 `readerApproximated: true`，访客视图显示说明 |
| `listChanges` | `published.changes {reader, after}` | |
| `getItem` | `item.get {objId, reader}` | |
| `getWrappedBody` | `item.wrapped_body {objId}` | |
| `retryResources` | `item.retry_resources {objId}` | |
| `listComments` | `comments.list {objId, view, type}` | |
| `listSaved` | `saved.list {kind}` + `item.cards` | |
| `getProfile` | `profile.get {did, reader}` + `item.cards`（精选） | |
| `setLike`、`setBookmark`、`setReadLater`、`setDislike`、`repost` | `interact.like {objId, on}`、`interact.bookmark {objId, on, public}`、`interact.read_later`、`interact.dislike`、`interact.repost` | 返回 `PersonalState`，直接写回卡片缓存 |
| `quote`、`comment` | `interact.quote {objId, text, audience, mentions?}`、`interact.comment {objId, text, mentions?}` | |
| `withdraw`、`editPost`、`editEntry`、`setAudience`、`retryDelivery` | `entry.withdraw {entry}`、`entry.edit {entry, text}`（评论 / 引用转发）、`entry.edit {entry, input, history: 'public' \| 'private'}`（正文）、`entry.set_audience {entry, audience}`、`entry.retry_delivery {entry}` | |
| `listVersions` | `item.versions {objId}` | 读者能看到的版本：自己持有的，加上作者仍提供的（沿 `base_on` 取） |
| `listDrafts`、`getDraft`、`saveDraft`、`deleteDraft`、`publishDraft` | `drafts.list`、`drafts.get {id}`、`drafts.save {id?, draft: {mode, input, scheduleAt?}}`、`drafts.delete {id}`、`drafts.publish {id}` | |
| `listMentions` | `mentions.list {cursor, limit: 8}` | 返回 `cards` |
| `peekTerms`、`acceptTerms` | `ui.bootstrap` 的 `settings.terms`、`terms.accept {version}` | 门户里登录读者的同意记录在 `portal.home` 的 `viewer.terms` |
| `peekPeople` | `ui.bootstrap` 的 `recentPeople`、`friends`、`following`、`identities` | @ 提及的候选，最近互动的人在前 |
| `publish`、`retryPublish` | `publish.create {key, input}`、`publish.retry {key}` | |
| `shareTarget`、`shareCapture` | `publish.share_target {capture_id}` → `{full_allowed, full_bytes}`、`publish.share_capture {capture_id, text, full, audience}` | 引用转发（K11）：话必填，确认键在有字以前不可用；“附全文”只在 `full_allowed` 时出现并写明占用。`publish.share_target` 不在 §3.12 里（待 A2 定）：调用失败就当不允许，开关不出现 |
| `uploadAttachment(fileOrFolder, kind, {signal, onProgress})` | `object.upload_target {name}` → SDK `importFiles` → `ensureUploaded({ bind })`（finalize 时绑进本人 `scratch` 桶的该 key）→ `object.register {objId, key}` | 文件/目录均以就绪 ObjId 交付；SDK 的 `probeFileMeta` 读出 mime、尺寸、时长和拍摄信息，写进 `cyfile`，随内容分发 |
| `fetchLinkPreview` | `publish.link_preview {url}` | 返回 `{title, summary, cover?}`，`cover` 是服务端取回的 `og:image`（`cyfile`） |
| `resolveSourceInput`、`follow`、`unfollow`、`pauseSource`、`listSources` | `sources.resolve {kind: 'follow' \| 'url', text}`、`sources.follow {resolution}`、`sources.unfollow {sourceId}`、`sources.pause {sourceId, paused}`、`sources.list`（只读 `sources`） | |
| `listThreads`、`getThread`、`recommendedTopics`、`draftThread` | `threads.list`、`threads.get {id}`、`threads.recommended`、`threads.draft {query \| topic, lang}` | K8 |
| `listThread` | `reading.list {list: <thread id>, query: {filter: 'all', topicId: null, search: '', showFiltered: false}, cursor, limit: 8}` | 结果多 `meta`（K7）和 `cards` |
| `listSourceItems` | `sources.items {source: {kind: 'spider' \| 'homestation', id}, cursor, limit: 8}` | 协议 §5.13；结果的 `obj_id` 换成 `objId`，`source.title` 是页面标题（启动参数带的 `title` 只在它回来以前用），`cards` 写进卡片缓存 |
| `testRule`、`putRule` | `rules.test {rule}`、`rules.put {rule}` | K6；`hits[].pending` 见协议 §5.13 |
| `createThread`、`updateThread`、`deleteThread`、`removeThreadItem` | `threads.create {query, name?, rule}`、`threads.update {id, name?, query?}`、`threads.delete {id}`、`threads.remove_item {id, obj_id}` | 写完通知 `threads`、`reading` |
| `setThreadFollow` | `threads.set_follow {id, follow \| null}` → `{thread}` | 整个替换（C3）；写完通知 `threads`。Goal 写回的 `patch` 由服务端合并，界面经 `ui.versions` 的 `threads` 重取 |
| `markOpened` | `reading.opened {obj_id}` → `{opened_at}` | 详情页打开时调，失败忽略；门户里不调 |
| `peekSyncStatus().spider` | `ui.bootstrap` 的 `syncStatus.spider` | Inbox 里的 Spider 对象数，首次初始化用；没有这个字段时只在空 Feed 下出现首次初始化 |
| `setMuteRule`、`setFilterRule`、`setTagOverride`、`markLessLike`、`setDefaultAudience` | `prefs.set_mute_rule {rule, on}`、`prefs.set_filter_rule {rule}`、`prefs.set_tag_override {objId, tag, override}`、`prefs.mark_less_like {objId}`、`prefs.set_default_audience {audience}` | 设置先在本地生效，写完后重取 bootstrap |
| `setFeatured` | `profile.set_featured {order}` | |
| `peekHome` | `ui.bootstrap` 的 `home` | `{ zone, user, defaultFeed, zoneFeed: { feed, name, writer } }`；发布框据此显示 Zone 主页选项，我的主页据此给出公开链接 |
| `setZoneListing` | `zone.set_listing {entry, listed}` | “我的发表”中的“同步到 / 移出 Zone 主页”；条目的 `zoneFeed: true` 表示已列入 |
| 媒体地址 | `GET /home/<user>/objects/<ObjId>/content?access=<token>` | 应用内用自己的主页（`ui.bootstrap.user`，所有者能读本地的全部对象，别人动态的内容不在本地时由服务按需再取）；门户用所看的 feed（`<user>` 或 `~zone`），匿名时不带令牌（`transport.setContentHome`）。令牌出现在 URL 中，已知风险；不改用 `/bucket/v1` 单 key 令牌的理由见《协议与实现》§9“媒体令牌” |

门户 store（`api/portalStore.ts`）只读：`portal.profile {feed}`（`getProfile`）、`portal.list {feed, kind?, cursor}`（`listPublished`）、`portal.item {feed, objId | key}`（`watchCard`、`getItem`、条目页）、`portal.comments {feed, objId, type}`（作者视图）、`portal.wrapped_body`；写方法一律拒绝（`homestation.portal.readOnly`）。路由先取 `portal.home` 得到默认发表流与读者；登录读者在他人主页上可以关注（调用自己 HomeStation 的 `sources.resolve` + `sources.follow`），匿名读者看到登录链接（登录页在 Zone 主机，回跳到同一门户页的 Zone 主机地址）。卡片的 `openDetail` 换算为 `/homestation/<user>/<key>`；在短域名上所有链接都指向 Zone 主机。

`ui.versions` 若带 `threads` 键，变化时按 `threads` 领域重取。

UI 尚未使用的服务方法：`candidates.admit`、`item.fetch`、`comments.set_listing`、`comments.sync`、`publish.task`、`profile.set`、`sources.sync`、`prefs.set_topics`、`prefs.set_collectors`、`prefs.set_comments_open`、`feedback.record`、`consumption.*`、`eval.*`、`admin.*`。

## 11. 连接 devnet 开发

后端示例 `devnet` 启动一组互相连通的 HomeStation 服务（`me` 的 Zone：Desktop 的用户 `me`，令牌 `tok-me`，同 Zone 第二个用户 `kai`，令牌 `tok-kai`；alice、bob、sarah、收录者 index 的 Zone 依次占用后续端口，再后一个端口是 RSS 夹具站），并写入种子数据。

```bash
# buckyos/src
cargo run -p homestation --example devnet -- --port 4131 --data-dir /tmp/homestation-devnet --fresh
# buckyos/src/frame/desktop
HS_BACKEND=http://127.0.0.1:4131 pnpm run dev
```

打开 `/homestation?hsDevToken=tok-me`（令牌存入 `localStorage['homestation.dev']`，也可直接写 `{"token":"tok-me","baseUrl":"/kapi/homestation"}`；删除该键回到 Mock）。门户：`/homestation/me`、`/homestation/kai`、`/homestation/~zone`；匿名访问加 `?hsDevToken=anonymous`，以 kai 的身份加 `?hsDevToken=tok-kai`；`http://www.localhost:<port>/` 模拟短域名的默认发表流。`HS_BACKEND` 让 Vite 把 `/kapi/homestation` 与 `/home/*` 转发到 `me` 的 Zone（门户只能看这个 Zone 的用户）。

真实后端 e2e：`pnpm exec playwright test --config=playwright.homestation.config.ts`（自行启动 devnet 于 4231–4236 和 Vite；`HS_DEVNET_BIN` 可指定已构建的 devnet）。


通用附件支持 `kind: file | dir`，与 image/video/audio 分开选择；目录引用作为 `content.type: files` 的部件发布，包含通用附件的批次保持全部附件的 ObjId。目录浏览和逐项下载遵守发布受众；支持 File System Access 的浏览器还可保存真实目录。文件夹 picker 基于 FileList，保留根和层级，但不能枚举空子目录；不支持目录选择的浏览器禁用该入口。每个文件最大 64 MiB，与服务端有界内容下载一致。

上传状态为 uploading/uploaded/failed/cancelled，保留具体 error、真实字节 progress；移除中断该任务，失败项可单独重试同一导入 session，成功登记后释放客户端 session。媒体入口按字节探测校验类型和非空，通用目录不压缩其中的图片。上传在 finalize 时绑定到服务给的 `scratch` key（7 天），`object.register` 读这个绑定确认它绑的正是该 ObjId，然后检查全部依赖并登记本用户对象与展示元数据；发布仍由 `publish.create` 的 key 保证幂等，正式发布时服务把每个附件绑进本人的 `published` 桶，撤回即解绑。
