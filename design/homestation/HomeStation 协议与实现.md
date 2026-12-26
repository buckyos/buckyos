# BuckyOS HomeStation 协议与实现

> **版本**：v0.2
> **日期**：2026-10-09
> **v0.2 变更**：一个服务进程服务 Zone 的所有用户（每人独立的发表流、投递入口与数据库），协议路径改为 `/home/<用户名>/...`；新增 DID 查询、Zone 汇总列表、默认发表流、门户 kRPC（`portal.*`）与 Zone 托管签名；删除“每 Zone 只为 owner 发表、同 Zone 用户不派生关注”的旧限制。
> **2026-10-26**：存储改为 RDB Instance + 应用对象桶（Named Bucket 迁移 P1-3 / P2-2 / P3-2）：所有用户与 Zone 汇总列表共用一个 rdb_mgr 实例 `homestation-main`（`owner` 列隔离）；发表的版本与附件绑定在 `user/homestation/<user>/{entries,published}`，预取在 `following-entries` / `following`（ambient），上传与抓取在 `scratch`（temp 7 天）；删除自管 pin（`retention.rs`、`homestation:<entry>`）与单机 `chunks/` 目录，单机与测试用独立 nfs-server。格式见《HomeStation Durable Data Schema》（§6）。
> **2026-11-29**（HomeStation UI 改进，`notepads/homestation-ui-improve-todo.md`）：Feed Object 增加 `mentions {dids}` 与 `content.user_status`，标签按 `person:` / `place:` 前缀分维度、按维度限数；长文改为包裹一个 `cydir`（`index.md` + `images/`）；`entry.edit` 接受完整输入并可选择不公开历史（§5.8）；草稿与定时发送（`drafts.*`，§5.9）；@ 提及与“提到我的”（§5.10）；自己的正文、转发、引用转发进入自己的待读列表（推翻 v0.6 的“不进待读”，§5.2）；关注内容撤回后删除本地副本（§5.11）；许可同意记录（`terms.accept`）；链接预览取回 `og:image` 作封面。
> **2026-11-29**（Spider 与秘密花园分离，`notepads/spider-garden-split-todo.md`）：Agent 可带 `home` 代主人调用一组方法（§4）；Spider 的抓取经 `capture.put` 进 Inbox（§5.6）；待读列表按 `list` 分开，筛选规则与 AI Thread（`rules.*`、`threads.*`，§5.13）；Inbox 扫描、关联与事件（`scan.*`、`relations.put`、`events.put`，§5.14）；Spider 库的桶 `spider`；花园读取接口 `/home/<user>/garden/<AppInstanceId>/…`（§3.6）；私人抓取的分享改为引用转发（`publish.share_capture {capture_id, text, full?, audience?}`、`publish.share_target`，§5.6），Feed Object 的 `source` 增加 `name`；删除来源页的自然语言订阅（Describe）、`channel` 来源与 `intents` 表。schema 4。
> **2026-11-30**（AI Topic 画报，`notepads/ai-topic-goal-pictorial-todo.md` HS2）：Thread 的 `follow` 改成有类型的结构，`threads.set_follow` 整个替换或由 Goal 合并写回（§5.13）；`inbox.search` 在 Inbox 里按文字找（§5.13）；`reading.list` 的 `meta` 带 `admitted_at`、`opened_at`，可按 `since` 只列之后加入的；`reading.opened` 记主人打开过的条目；Agent 白名单加 `threads.draft`、`threads.create`、`threads.set_follow`、`inbox.search`（§4）；`ui.versions` 加 `threads`。
> **2026-12-02**（Agent 浏览器产品调整，`notepads/agent-browser-product-upgrade-todo.md` BK3、S0-5）：`sources.items` 按一个来源列出 HomeStation 里它的全部对象（Inbox 加各待读列表，新的在前，§5.13），供 Desktop 从「Agent 浏览器」的源站列表跳过来看；只给主人，不进 Agent 白名单。不改 schema。
> **2026-12-06**（#797）：待读列表按发表时间排序：`order_key` 是条目的 `iat`，不晚于到达本 Station 的时间；被过滤的候选同样。列表已满且条目比窗口里留下的都旧时不入列，留作候选（关注补看里能看到）；默认 Feed 与 Thread 相同。`admitted_at` 不变（`since`、`meta.admitted_at` 照旧）。不改 schema，已有条目不重算。
> **2026-12-25**（#928）：只进 Thread 的条目能显示媒体。此前“打开时准备”没有实现，这些条目的文件在本 Station 没有记录，卡片缺文件描述，主人读 `/content` 也是 404。现在主人的卡片从本 Zone 的 named store 补文件描述，主人读文件时按需取回，`reading.opened` 准备其余资源（§5.2）。已有条目同样恢复，不改 schema。
> **2026-12-25**（对象桶设计 H）：取不到资源时能区分“来源不让读”和“字节不存在”。`objects/`、`chunks/` 的 404 在读者无权读时带 `hs-reason: not-readable`（§3.3），资源状态增加 `denied`（§5.2）。来源 Station 还是旧版时没有这个头，仍记 `unavailable`。不改 schema。
> **2026-10-17**：关系改读 Message Center 的 `friend_state` 与用户 tag（`Contact.groups` 已删除）；主动关注写回 `homestation.following` tag；好友同步由联系人变更事件驱动，不再每小时轮询；`sources.resolve {kind: follow}` 只接受 DID（§5.5）。
> **文档定位**：《BuckyOS HomeStation 架构设计》v0.7 的首版实现说明，面向实现与联调团队。记录线格式、跨节点接口、Owner kRPC、持久数据、运行方式与验证方法，以及对架构 §21 待定项采取的实现选择。
> **代码**：`src/frame/homestation`（crate `homestation`）；Desktop 前端在 `src/frame/desktop/src/app/homestation`。
> **约定**：本文的“实现选择”都可以在宣布网络格式稳定前修改；凡与架构不一致之处以架构为准，并在 §9 列出。

## 1. 范围与落点

首版在一个服务进程内实现架构 §4.3 的全部逻辑模块。进程服务 Zone 的所有用户：`Host`（`host.rs`）持有用户表与 Zone 级状态，每个用户一个 `Station`（发表流、投递入口、待读管线、设置与评价；数据库里属于该用户的行与该用户的桶），首次用到时打开，服务启动时打开全部用户。按文件划分：

| 模块（架构 §4.3） | 文件 | 说明 |
| --- | --- | --- |
| Zone 服务 | `host.rs`、`users.rs`、`zone.rs` | 用户表（system config `users/*`）、按用户打开 Station、DID 查询、门户 kRPC、Zone 汇总列表与默认发表流 |
| 对象与校验 | `protocol.rs`、`objects.rs`、`sign.rs` | Feed Object / Head / 关注声明 / 消费证明 / 共享评价；ObjId、JWT、入口命名空间校验；本地对象库；`Storage`（named store 与用户桶） |
| 定位与密钥 | `directory.rs` | DID → Zone → HTTP 源站；签名者授权；单机配置与名字服务两种实现 |
| Publish Service | `publish.rs` | 签发对象与 Head（串行 seq）、发表流变化序列、读取授权、发布任务 |
| 发表流读取 | `stream.rs` | 展示读取、变化读取、条目 Head、对象 / chunk、作者评论视图、门户资料、收录索引 |
| Social Ingress | `ingress.rs` | CYFS dispatch 接收、准入、幂等；Push 与 Pull 共用的入库与 Head 合并 |
| Delivery | `delivery.rs` | 发件箱、dispatch 发送、结果分层、重试 |
| Pull | `pull.rs` | 关注对象的变化同步、按 ObjId 取对象与 chunk、远端入口解析、收录者冷启动 |
| Subscription / Source Manager | `sources.rs` | Follow / URL 来源，关注声明，好友派生关注 |
| Spider Runtime | `spider.rs` | RSS / Atom 与网页链接卡片、快照 |
| Evaluation Service | `evaluation.rs` | 身份 / 内容按需评价、路径绑定、人工修正、变化通知、共享 |
| Selection / Reading List | `selection.rs`、`resources.rs` | 有效标签与过滤、不看规则、打分、资源准备、待读列表、关注补看 |
| 筛选规则与 AI Thread | `rules.rs` | 待读列表的规则（机械条件 + 可选扫描）、匹配与回填、Thread、推荐向导 |
| Inbox 扫描与关联 | `scan.rs` | 扫描待办、扫描结论、对象间关系、事件 |
| 花园读取接口 | `garden.rs` | `/home/<user>/garden/<AppInstanceId>/…`：花园 App 读 Spider 库，App 可用性与来源授权、跨域、阅读上报（§3.6） |
| Comment Sync / Index | `comments.rs`、`interact.rs` | 评论与特殊评论、多维护者视图、统计、讨论追踪 |
| Local Feedback / Receipt | `feedback.rs` | 临时行为事件、消费约定与证明 |
| Web UI 支撑 | `projection.rs`、`api.rs`、`http.rs` | UI 投影、Owner kRPC、HTTP 路由 |

运行形态（`main.rs`）：

- **BuckyOS 服务模式**：kernel service `homestation`，端口 4130；kRPC 经网关通用路由 `/kapi/homestation`；协议路径 `/home/*` 由 `boot_gateway.yaml` 转发到本服务。
- **单机模式**：`homestation --data-dir <dir> --config <json>`，Zone、用户、密钥、对端、联系人与该 Zone 的 nfs-server 都写在配置里（§7.2），用于开发与多节点测试。

Zone 的每个用户都是一个发表者：服务模式下用户来自 system config 的 `users/<id>`（`profile.did`、显示名，`settings.state` 不是 active 的不服务），用户名就是 `/home/<用户名>` 与门户 `/homestation/<用户名>` 的路径段。同 Zone 用户之间的关注、投递与读取与跨 Zone 相同；Zone 内的请求走本机监听（§3.1）。

Zone 的 Agent 也是发表者（2026-10-23）：`users/<owner>/agents/<agent_id>/{spec,settings,profile}` 中有 spec、`settings.enabled && settings.homestation` 的 Agent 以短名（AgentDID 的第一段，与用户名共享命名空间）作路径段 `/home/<短名>`，DID 取 `spec.agent_doc.id`，显示名取 profile，默认不进 Zone 汇总列表（`zone_feed_writer=false`，可由 `zone_feed_writers` 覆盖）。用户表每 60 秒刷新（`Host::refresh_users`）：新建的 Agent 无需重启即被服务，用户集合变化时每个站点重新派生 zone 依据的关注（§5.5）。资料（`/home/<user>/profile`、`profile.get`、`GET /home/?did=`）带 `kind: person | agent`，Agent 另带 `owner`。Agent 的运行 App 以 Agent 身份调用 kRPC（§4 路由）；Agent 没有自己的 Message Center 联系人，受众只用 `public`。关 `homestation` 或删除 Agent 后它从用户表消失，它的行（`owner = <短名>`）与桶留在原处。

## 2. 对象与线格式

### 2.1 通用规则

- ObjId = `<obj_type>:<hex(sha256(JCS(claims)))>`，与 ndn-lib `build_named_object_by_json` 一致；对象内引用一律写这种 hex 形式，接收时也接受 base32 并归一。对象内不允许浮点数（JCS 失败时锁定版本的 ndn-lib 会静默哈希 `{}`，因此先行拒绝），`cyfile` 的媒体 meta 和 `cyevent` 的 `place.geo` 除外。
- 签名对象以 JWT（EdDSA）承载，claims 就是对象本身，header `kid = <签名者 DID>#<key id>`。ObjId 只由 claims 计算，与是否签名无关。
- 签名者可以是 `publisher` 本人、其 DID Document `authentication` 列出的密钥、`owner == publisher` 的设备，或发表者所在 Zone 的设备（**Zone 托管**：设备文档的 `zone_did` 与发表者的默认 Zone 相同；本 Zone 用户直接查用户表）。服务模式用 OOD 设备私钥（`<device DID>#main_key`）替 Zone 的所有用户签名；单机模式用配置中的 Zone 密钥，配置里的用户自动登记该签名者。
- 大小上限：对象 ≤ 64 KiB（dispatch 默认值）；内联正文（text + title + summary）≤ 8000 字符；部件 ≤ 9；标签按维度：话题 16、人物 16、地点 4，每个标签 1–64 字符（前缀之后不能为空）；提及 ≤ 20 个 DID；状态文字 ≤ 40 字符、预设 ID ≤ 64 字符。

| obj_type | kind | 用途 |
| --- | --- | --- |
| `cyfeed` | `post` / `comment` | Feed Object（架构 §5） |
| `cyfhead` | `feed_head` | 入口状态 Head（§16.5） |
| `cyfollow` | `follow` | 关注声明（E17） |
| `cyfproof` | `consumption_proof` | 消费证明（§11.3） |
| `cyfeval` | `evaluation` | 对外共享的评价（§6.5） |
| `cyfile` / `cydir` / ChunkList | — | 标准文件、目录和分块依赖。常用 meta（`mime`、尺寸、时长、拍摄信息等，《CYFS 标准对象》§10.1）写进 `cyfile`，随内容分发；HomeStation 接口的 `file` 字段就是标准 `cyfile` JSON |

### 2.2 Feed Object（`cyfeed`）

FeedObject 是 CYFS 标准对象（2026-12-04 冻结为 v1）：字段、值域、`act`、`content.type` 与 `wraps` 的对应、上限和结构校验以 cyfs-ndn 的《CYFS 标准对象》§18 为准，实现是 `ndn_lib::FeedObject`（`feedobj.rs`；websdk 是 `ndn.FeedObject`）。它能包裹同一文档 §19–§23 和 §27 的商品、订单、活动、邮件和足迹（`cyprod`、`cyorder`、`cyevent`、`cymail`、`cyfoot`）。HomeStation 的 `protocol.rs` 直接用这些类型，只在上面加自己的扩展（`FeedObjectExt`：评论目标的键、部件、搜索文字）。

HomeStation 自己的约定：

- **标签维度**：`person:<名字>`、`place:<地名>` 是人物、地点标签，其余是话题。人物不要求是 HomeStation 用户；要通知某个有 DID 的人用 `mentions`，两者不混用。
- **长文**：`content.type = article`，`wraps` 一个 `cydir`：`index.md`（`text/markdown` 的 `cyfile`）和可选的 `images/` 子目录，其中每个文件就是发表时登记的图片 `cyfile`；正文用 `images/<文件名>` 引用它们。一个 ObjId 覆盖全篇，不受 9 个部件和内联 8000 字的限制。网页快照（§5.6）仍是包裹单个 `text/html` `cyfile` 的长文。
- **不认识的 `content.type`**：按开放值域原样保存和投影；Desktop 的卡片和详情页按 `content` 的标题、摘要、封面显示，专门的卡片（商品、活动等）属于产品。

接收方的结构校验（`validate_feed_object`，A48）：先做标准对象的 `validate()`（§18 的规则：闭合值域、`act` 的约束、引用是 ObjId、链接是 http(s)、标签和提及的上限、评论的形态），再做 HomeStation 的检查：`entry` 能解析成本服务认得的入口。规范 JSON ≤ 64 KiB（`MAX_OBJECT_BYTES`）。评论目标：`repost`/`quote` 为 `wraps`，其余为 `comment_on`。

### 2.3 Head（`cyfhead`）

```json
{ "kind": "feed_head", "publisher": "<DID>", "entry": "<入口>", "seq": 3, "state": "withdrawn", "updated_at_ms": 1791433800000 }
```

`active` 必须带 `current`，`withdrawn` 不能带。**实现选择**：比架构 E14 示例多一个 `publisher` 字段，用来直接验证“签名者被入口控制者授权”和“入口位于该发表者命名空间”，无需从 Zone 反查 DID。

### 2.4 入口与键

- 入口 URL：`https://<zone>/home/<user>/<namespace>/@/<key>`，user 为用户名（`[A-Za-z0-9_.-]`，`~zone` 保留给汇总列表、不能作入口），namespace 为 `feed`（正文、评论、引用转发）、`reactions`（点赞、点踩、公开收藏、普通转发）、`follows`（关注声明）。键字符集 `[A-Za-z0-9._-]{1,128}`。DID 形式的入口（E08）只接受名字系统解析出 `owner == publisher` 的内容 DID。
- 引用形式（2026-10-29，[key url.md](../key%20url.md) §6 / 裁决 D10、D11）：入口、发表流、投递入口、Follow 等跨 Zone 持久引用一律是 `https://<zone>/home/<user>/...`，它也是这些对象的默认 Object URL；本 Zone 内 `obj://homestation/home/<user>/...`（含 `obj://homestation/home/~zone`）是同一对象的别名，只在输入时归一化为 https 形式（`evaluation::path_to_entry`），不写入签名内容。旧的 `cyfs://<zone>/home/...` 形式不再解析。
- DID Object Provider：`/kapi/homestation/obj/home/<user>[/feed[/@/<key>]|/inbox]`（`src/obj_provider.rs`），Card 的 `alsoKnownAs` 依次为 https 默认 URL、Provider 端点与 `obj://` 别名，Profile 在 `?type=profile`；读取走 `/home/<user>/...` 协议路径的同一读者规则（会话令牌）。inbox 投递动作仍是 CYFS dispatch 的 `PUT https://<zone>/home/<user>/inbox`，Provider 只暴露其 target。
- 发表时的键：正文 `p-<随机>`、评论 `c-…`、引用转发 `q-…`、分享抓取 `clip-…`。
- **互动键摘要**（§21）：`<type>-` + `hex(sha256("homestation/reaction/v1\n<互动者 DID>\n<目标 ObjId>\n<type>"))` 的前 16 字节；关注键 `f-` + `hex(sha256("homestation/follow/v1\n<关注者>\n<被关注者>"))` 前 16 字节。
- 入口归属（§5.4 规则 2）：`home_of(publisher) == 入口的 (zone, user)`；同 Zone 其他用户的路径不算。不满足时对象按终态对象处理，Head 直接拒绝（A46）。
- 版本归属（规则 3）：只有声明同一入口、发表者相同的对象才记为该入口的版本；Head 的 `current` 指向的对象到达后同样核对。

### 2.5 关注声明、消费证明、共享评价

```json
{ "kind": "follow", "publisher": "<Bob>", "iat": 1791421200, "entry": "https://<Bob Zone>/home/bob/follows/@/f-…", "target": { "publisher": "<Alice>", "stream": "https://<Alice Zone>/home/alice/feed" } }
{ "kind": "consumption_proof", "publisher": "<Bob>", "iat": …, "target": "<ObjId>", "action": "video_complete", "result": { … }, "receiver": "<DID>", "agreement": "agr-…", "nonce": "…" }
```

共享评价把置信度写成整数千分比 `confidence_permille`（HomeStation 自己的对象内不允许浮点数；`cyfile` 是 CYFS 标准对象，常用 meta 里的 `geo`、`exposure` 带浮点数，不受此限）。

## 3. 跨节点协议

### 3.1 定位（§4.4 发现）

DID → 主页（zone + 用户名）：

- 本 Zone 用户：查用户表（DID 的主机名落在本 Zone 下而查不到时，最多每 5 秒重新加载一次用户表）。本 Zone 内找不到的身份没有 HomeStation（`NotFound`）。
- 其他身份：先得到 Zone（owner document 的 `binded_zone_list` 第一项；列表为空时取 owner DID 本身，支持自托管 Zone；owner document 解析失败时使用输入 DID），经 `DID::to_host_name()` 转为主机名，再问该 Zone：`GET https://<zone>/home/?did=<DID>` → `{ did, user, stream, inbox }`，404 表示该 Zone 不托管这个 DID。正反结果都缓存 10 分钟；网络失败不缓存。单机模式查配置（`directory.identities.<did>.user`）。

Zone → HTTP 源站：`https://<zone>`，可在服务 settings 的 `peers` 或单机配置的 `directory.zones` 声明；**本 Zone 映射到本机监听**（服务模式 `http://127.0.0.1:4130`），同 Zone 用户之间的读取与投递不绕公网网关。发表流 `https://<zone>/home/<user>/feed`，投递入口 `https://<zone>/home/<user>/inbox`，`GET /home/<user>/profile` 也返回这两个地址。

### 3.2 读者身份

| 方式 | 头 | 读者 |
| --- | --- | --- |
| 无 | — | 匿名，只得公开条目 |
| 会话令牌 | `Authorization: Bearer <session token>` 或 `?access=<token>` | 同 Zone 用户，读自己的主页得到所有者视图；其他 Zone 的用户持目标 Zone 签发的 External 会话 |

其他 Zone 的用户持目标 Zone verify-hub 签发的 External 会话读取，读者是会话主体的 DID。HomeStation 代表某个用户 Pull 时，经 `CrossZoneClient` 以该用户身份换取会话（`pull.rs`）；门户预览则匿名读取。其他 `Authorization` 方案会被拒绝（`auth.rs` 的 `reader_from_request`）。

### 3.3 HTTP 路径

Zone 级：

| 方法与路径 | 说明 |
| --- | --- |
| `GET /home/` | Zone 索引：`{ zone, zoneDid, zoneName, defaultFeed, zoneFeed: { feed: "~zone", stream } }` |
| `GET /home/?did=<DID>` | DID 查询：`{ did, user, stream, inbox }`；不托管该 DID 时 404 |
| `GET /home/~zone/feed?mode=display\|changes` | Zone 汇总列表（§5.7），参数与个人发表流相同 |
| `GET /home/~zone/profile` | 汇总列表资料：名称、`avatar`（Zone 图标，可无）、`stream`、条目数 |
| `GET /home/~zone/objects/<ObjId>[/content]` | 列入条目的对象，由发表者的 Station 按读者授权提供（门户媒体） |

每个用户（`<user>` 不存在时 404，投递入口为 `no-handler`）：

| 方法与路径 | 说明 |
| --- | --- |
| `GET /home/<user>/feed?mode=display[&kind=&cursor=&limit=&objects=1]` | 展示读取：当前有效条目，按 `iat` 倒序；`kind` = `all`/`feed`/`posts`/`comments`/`reposts`/`reactions`/`follows`/`work`/`product`（非所有者的 `all` 不含互动与关注） |
| `GET /home/<user>/feed?mode=changes&since=<cursor>[&limit=&objects=1]` | 变化读取：`since` 之后的 Head 变化（含受众变化，`kind=audience`）；游标早于压缩点时 `resync: true` |
| `GET /home/<user>/<feed\|reactions\|follows>/@/<key>` | 条目当前 Head（JWT）；不存在与无权读取同为 404 |
| `GET /home/<user>/objects/<ObjId>` | 对象（JWT 或 canonical JSON）；受限条目附 `hs-audience: restricted`。读者无权读，或本 Station 不认识这个 ID 时，404 带 `hs-reason: not-readable`（两种情况的回答相同，不透露 ID 是否存在）；有权读但字节已不在时是不带此头的 404。`/content`、`/ref`、`/save` 相同 |
| `GET /home/<user>/objects/<cyfile ObjId>/content` | 文件内容（Range），供媒体元素使用。这个路由和 Desktop 同源，活动类型不会在这里执行：只有图片、音视频、PDF、纯文本内联，其余 `application/octet-stream` 加下载，都带 `nosniff`、CSP、`no-referrer`。主人读的文件在本 Station 还没有记录时按需取回（§5.2）；来源不让主人读时回 403 |
| `GET /home/<user>/objects/<cyfile ObjId>/ref` | 文件在 nfs-server 数据面上的绑定和只读令牌。令牌是持有即可读的链接，所以只对公开条目和 owner 发放；受限条目的读者走 `/content`，每次按受众判定。没有绑定（或刚发布、绑定索引还没刷新）时回 204，读者改走 `/content` |
| `POST /home/<user>/objects/<cyfile 或 cydir ObjId>/save` | 存进读者自己的文件的第一步：按读取同样的受众判定，内容须完整在本 Zone（owner 读别人的文件时按需取回），再经 nfs-server `bucket.grant_holdings`（`obj://ndm/grant`）把这个对象授予“会话用户 + 会话 App”，返回 `{obj_id, kind}`；客户端随后用自己的会话调 NFSP `commit_object`。只有本 Zone 账号的会话可用（External、Agent、受限会话 403），文件夹里的文件按自己的对象 ID 单独保存 |
| `GET /home/<user>/chunks/<ChunkId>` | chunk 数据，接收方按 ChunkId 校验；404 的 `hs-reason` 同 `objects/` |
| `GET /home/<user>/comments?target=<ObjId>[&type=]` | 作者视图（目标是该用户的版本）或收录者视图（收录模式） |
| `GET /home/<user>/profile` | 门户资料：DID、用户名、名称、简介、`avatar`（Message Center 中本人联系人的公开头像，可无）、发表流 / 投递入口、关注者数、作品精选（按读者过滤） |
| `GET /home/<user>/index/recent?since=&limit=` | 收录者最近收到的公开发表（冷启动） |
| `GET\|POST\|OPTIONS /home/<user>/garden/<AppInstanceId>/…` | 花园读取接口（§3.6） |
| `PUT /home/<user>/inbox` | CYFS dispatch 投递（§3.4） |
| `GET /home/<user>/inbox?dispatch-status=<ObjId>` | dispatch 状态查询：要求认证，只回答投递方和 owner，其他人一律 `unknown-dispatch` |

列表响应不签名，条目是签名的 Head。展示 / 变化读取的 `objects` 是“随附”：读者有权读的对象及其部件（ObjId → JWT/JSON），接收方逐个按 ObjId 校验（§5.5）。条目的 `restricted` 与 `tier`（`public`/`followers`/`friends`/`group`/`dids`）是不签名的附带信息。

对象读取授权（A32）：对象必须属于某个读者可见、且未撤回的条目（`object_grants`；FileObject、ChunkList 和 DirObject 的授权递归延伸到其全部内容依赖，被包裹的 Feed Object 延伸到其部件与 Head）。Head 对象在条目撤回后仍可读，以保留撤回的发现能力。私人对象（私有收藏、私人抓取）只有 owner 可读。

### 3.4 投递入口（CYFS dispatch）

请求：`PUT /home/<user>/inbox`，`Host: <zone>`，`Content-Type: application/cyfs-named-object+jwt`，`cyfs-obj-id: <base32 ObjId>`，`cyfs-original-user: <发表者>`；受限条目另带 `hs-audience: <tier>`。每次一个对象：发表时依次投递对象和它的 Head，接收方对两者的到达顺序不作假设（A24）。

接收方顺序：用户存在（否则 404 `no-handler`）→ 目标归一化（必须是该用户的 `/home/<user>/inbox`，否则 404 `no-handler`）→ 内容类型（415）→ 大小（413）→ `validate_cyfs_dispatch_body`（400 `invalid-object`）→ 只接受 JWT（400 `signature-required`）→ 验签（403 `invalid-signature`；签名者密钥暂不可得为 503 `signing-key-unavailable`、可重试）→ 幂等（已接收的 ObjId 直接返回 `accepted`）→ 准入 → 入库。

准入（§7.3，按收件用户）：

| 对象 | 准入条件 | 披露 |
| --- | --- | --- |
| 关注声明 | `target.publisher` 是该用户 | 好友或已关注者 `preferred`，否则 `candidate` |
| 评论 / 互动 | 目标是该用户的版本，或是该用户追踪的讨论 | 同上 |
| 正文、转发 | 发送者是好友、已关注对象或配置的收录者；或对象的 `mentions` 含该用户（只准入对象，不因此成为候选） | 同上 |
| Head | 入口已知，或发送者满足上面任一关系，或是该用户的关注者 | 同上 |
| 消费证明 | `receiver` 是该用户 | `candidate` |
| 任何对象 | 发送者被拉黑：`rejected not-admitted`；非好友每小时超过 500 次：`rejected rate-limited` | — |

收录模式接受任何人的公开提交，并把公开 Feed Object 记入收录索引。

结果按 ndn-lib `CyfsDispatchResult` 编码：`accepted` 200、`rejected` 4xx/5xx 带 `reason` 与 `retryable`。**实现选择**（§21 披露字段编码）：准入披露写在状态体的附加字段 `admission`（`candidate`/`preferred`），只随 `accepted` 出现；`disclose_admission = false` 时省略。

发送方（§7.4、A73）：已知没有 HomeStation 的接收方（本 Zone 的 Agent、缓存中的否定回答）不入队；查询主页得到“没有”时以不可重试的 `no-homestation` 结束；`accepted` 记为完成；`cached`、无响应（含 `cyfs-dispatch-error`）、可重试的 `rejected` 继续重试，退避 `5s × 2^n`、上限 1 小时、最多 12 次，之后标记失败，可由用户重试；不可重试的 `rejected` 停止。发布任务的投递进度只统计对象投递，不统计 Head。

Push 对象（§13.1）：

| 发表 | 接收方 |
| --- | --- |
| 正文 / 引用转发 | 受众内已知的人：公开与关注者受众为关注者 ∪ 好友，好友受众为好友，分组为组员，指定 DID 为名单；公开时另加收录者 |
| 评论 | 原作者；目标公开时另加已发现的讨论参与者、评论受众内已知的人、收录者 |
| 点赞 / 公开收藏 | 原作者；目标公开时另加收录者 |
| 普通转发 | 原作者、受众内已知的人、收录者 |
| 关注声明 | 被关注者 |
| 编辑 / 撤回 / 再次互动 | 该条目此前的全部接收方，加当前受众 |
| 提及（任何带 `mentions` 的发表） | 另加被提及者中当前受众允许读取的人；提及不扩大受众 |

### 3.5 接收方的 Head 规则（§16.6）

每个入口只保留已验证的最高 seq；更低 seq 无论何时到达都忽略（A23）；同 seq 不同内容记录 `conflict_obj_id`，冲突期间该条目不计入互动统计，UI 显示 `conflict`（A30）；签发更高 seq 即消解。Head 可以由任何持有者转交（A50）。对象内容可以淘汰，入口的 Head 保留在 `heads` 表。

### 3.6 花园读取接口（2026-11-29，TODO §3.4、§3.12 K10）

花园 App 读主人 Spider 库（桶 `spider`，Personal Site Protocol §2）的唯一途径，`garden.rs`。基址 `/home/<user>/garden/<AppInstanceId>/`，`@` 原样或 `%40`。

| 方法、路径 | 内容 |
| --- | --- |
| `GET sources.json` | `{schema: "buckyos.garden.sources/1", title, language, reading, sources: [{id, title, home_url, lang, kind, state, checked_at}], updated_at}`。只列这位访客能读的已授权来源；`title` 取授权里的，空时是 app id；`state` 按 PSP §3.1 合成（`paused` → 开着的升级请求 `needs_upgrade` → `preparing`/`failed` 照原样 → `feed` 的 `status.state`，没有 `feed` 是 `preparing`）；`checked_at` 取 `feed` 的 `status.checked_at`；`reading` 只对主人是 `spider.json` 的 `reading.enabled`，别人是 `false`；`updated_at` 是 `spider.json` 与这些 `feed` 的最大值 |
| `GET feed/<source>.json` | PSP §3.2 原样，`items[].image` 改写 |
| `GET a/<article>.json` | PSP §3.3 原样，`blocks[].src`、`thumb`、`images{}.key` 改写；文章的 `source` 不可读时 404 |
| `GET img/<sha256>.<ext>` | 图片字节。这个花园有一个这位访客能读的来源就给（文件名是内容哈希，已知风险）；`Cache-Control: private, max-age=31536000, immutable`，ETag 是 ObjId，`nosniff` |
| `GET events.json` | `{schema: "buckyos.garden.events/1", events: [{id, title, summary, articles: [{id: <article>, adds, title, source, at}], updated_at}], updated_at}`：HomeStation 的事件（§5.14），成员按候选的 Spider 路径换成文章 id，只留可读来源的；`title` 取对象标题，`at` 是抓取时刻（`iat` 毫秒）；没有文章的事件不出现；新的在前 |
| `POST _read` | 只收主人的会话。正文按 PSP §3.6 整批校验（≤ 16 KiB、1–50 条、每条恰好五个字段），不合格 400；原样写成 `_read/<UTC yyyymmdd>/<ULID>.json`（`expires_at` 90 天），回 204；`reading.enabled` 为假时不写、照样 204。不另限频率：只有主人能写，桶配额兜底 |
| `OPTIONS …` | 预检：只做第 1 步和 `Origin`，回 204 |

改写：`_data/img/<64 位十六进制>.<1–5 位小写扩展名>` → `img/…`；别的值（不是图片 key 的）给 `null`。

**判定顺序**（`handle`）：

1. `<user>` 有主页；`<AppInstanceId>` 能解析、主人就是 `<user>`；`spider.json` 在、`gardens` 有它；App 已安装（`GardenApps::installed`，服务模式 `AppAvailabilityResolver::resolve_installation`）。否则 404。
2. 访客：没有 `Authorization` 是匿名；`Bearer <本 Zone 会话>` 按会话判定（同 §3.2 的 `authenticate`，令牌不对 401，受限会话的拒绝 403），会话 DID 是主人就是主人；其他人取本 Zone 账号（Agent、External 会话按匿名）。非主人要 App 可用性允许（`check_user`，不允许时再看 `check_guest`：登录的访客不会比匿名少看）；不允许 403 `homestation.garden.notAllowed`。会话的目标 App 不要求是这个花园。
3. 来源：文章、`feed` 的来源必须在授权的 `sources` 里、仍在 `spider.json.sources[]`；非主人还要求它的 `needs` 不是 `login`，除非授权里 `login: true`。否则 404。
4. `Origin`：有就必须是这个 App 的主机，或请求自己的主机（`Host` / `X-Forwarded-Host`，K12 的同源读取）。App 的主机是它 `www` 的 `sub_hostname` 和指向它的网关快捷方式（`services/gateway/settings` 的 `shortcuts`），各成 `<label>.<zone>` 与 `<label>-<zone>`（`_` 是 Zone 主机），同 `boot_gateway.yaml` 的 `get_app_info_from_req`；比对只看主机名。不对就 403 `homestation.garden.origin`（GET 在第 3 步之后、`_read` 在写之前）。

**跨域头**：`Origin` 对上了，所有回应（含错误）带 `Access-Control-Allow-Origin: <Origin>`、`Access-Control-Allow-Credentials: true`；预检另带 `Access-Control-Allow-Methods: GET, POST, OPTIONS`、`Access-Control-Allow-Headers: Authorization, Content-Type`、`Access-Control-Max-Age: 600`。没有 `Origin`（`script` 花园在服务端调用）不加跨域头。所有回应带 `Vary: Origin, Authorization`。

**缓存**：JSON 是 `Cache-Control: no-cache`，ETag 是正文 SHA-256 的前 32 位十六进制，`If-None-Match` 对上回 304。

**错误**：404 花园不存在或没授权、对象不存在或来源不可读；403 访客不能用这个 App、不是主人上报、`Origin` 不对；401 令牌不对；400 上报正文不合格。正文同其他协议路径 `{error, message}`。

单机模式的 App 信息来自配置 `garden_apps: {"<AppInstanceId>": {users, guest, hosts}}`（`StaticGardenApps`）。

## 4. Owner kRPC（`/kapi/homestation`）

请求 `{method, params, sys:[seq, token]}`，成功 `{result, sys:[seq]}`，失败 `{error: "<code>: <message>", sys:[seq]}`（HTTP 200）。可选字段省略而不是返回 `null`（关注补看条目的 `firstAdmittedAt`/`openedAt` 按类型保留 `null`）。

**路由。** 除 `portal.*` 外都在调用者自己的 HomeStation 上执行：按会话 DID（没有时按会话用户名）找到该用户的 Station；这个 Zone 里没有该用户时返回 `forbidden: homestation.noHome`。会话 DID 的判定：Agent 类主体（`principal_kind = agent`）就是其 DID；App 类主体若其 app id 是本 Zone 某个 Agent 的 AgentId（Agent 的运行 App），DID 是该 Agent 的，否则是账号 `users/<id>/doc` 绑定的 DID。读别人的主页只能通过 `portal.*` 或 `published.list {owner}` 的远程读取（同 Zone 也走协议路径）。

**Agent 代主人调用**（2026-11-29）。参数带 `home: <用户名>` 且那不是调用者自己时：调用者 DID 是本 Zone 的 Agent，它的 `owner_did` 是 `home` 那个用户的 DID，权限模式（`AgentSpec.permission_mode`，读进用户表的 `agent.permission_mode`）是 `read_write`，方法在白名单里（`host.rs` `AGENT_FOR_OWNER_METHODS`）：`capture.put`、`capture.held`、`rules.list`、`rules.put`、`rules.delete`、`rules.test`、`threads.list`、`threads.get`、`threads.draft`、`threads.create`、`threads.set_follow`、`inbox.search`、`reading.list`、`sources.list`、`scan.pending`、`scan.put`、`relations.put`、`events.put`（2026-11-30 加了 `threads.draft`、`threads.create`、`threads.set_follow`、`inbox.search`：对话里 Agent 代主人建 Thread 并交给 HomeStation Goal，Goal 写回画报、在 Inbox 里找材料；`threads.update`、`threads.delete`、`threads.remove_item`、`reading.opened` 仍只给主人）。不满足回 `forbidden: homestation.agentNotAllowed: <原因>`（别人的主页、不是 Agent、只读、方法不开放）。通过后在主人的 Station 上执行；`rules.put` 和 `threads.create` 的规则记 `by: agent`（主人建的 Thread 是 `wizard`），`relations.put`、`events.put` 的 `by` 是 Agent 的 DID。不带 `home` 或 `home` 是自己时照旧；人带别人的 `home` 也被拒。

**门户（会话可选）。** `portal.*` 不带令牌也能调用；带了无效令牌按匿名处理，以免过期会话挡住公开页面。读者是会话用户（读自己的主页得到所有者视图）或匿名。

| 方法 | 说明 |
| --- | --- |
| `portal.home {}` | `{ zone, zoneName, zoneIcon, defaultFeed, zoneFeed: "~zone", viewer: { did, user, name, zoneFeedWriter, terms } \| null }`；`zoneIcon` 为 Zone 展示设置中的图标（无则 null）；`terms` 是该用户的许可同意 `{version, acceptedAt}` 或 `null`（门户据此决定是否先出示协议，同意走该用户自己的 `terms.accept`），只在本 Zone 用户上有 |
| `portal.profile {feed}` | 用户主页资料（同 `profile.get`，另含 `user`、`kind: "user"`）或汇总列表资料（`kind: "zone"`） |
| `portal.list {feed, kind?, cursor?, limit?}` | 同 `published.list` 的形状（`entries`、`cards`、`nextCursor`）；汇总列表的条目带 `user` 与 `zoneFeed: true` |
| `portal.item {feed, key \| objId}` | `{ entry?, card }`；`key` 是 `feed/@/<key>` 的入口键，返回当前版本 |
| `portal.comments {feed, objId, type}` | 作者视图的评论；汇总列表按对象找到发表者 |
| `portal.wrapped_body {feed, objId}` | 长文正文 |

`feed` 是用户名或 `~zone`。

| 分组 | 方法 |
| --- | --- |
| UI 状态 | `ui.versions`（各领域变化计数：`reading`、`candidates`、`published`、`comments`、`saved`、`sources`、`prefs`、`profile`、`evaluation`、`drafts`、`mentions`、`threads`（`threads.set_follow`）；只在数据真正变化时递增，UI 轮询后按需重新验证）、`ui.bootstrap`（含 `user`、`followers`、`following`、`friends`、`groups`（用户 tag，`{id, name, members}`，`id` 与 `name` 都是 tag 文本）、`identities`，供预览读者与“不看”选择；`recentPeople`：最近评论、转发、点赞过谁的发表，@ 过谁、被谁 @ 的 DID，新的在前，至多 20 个；`settings.terms`：`{version, acceptedAt}` 或 `null`；`syncStatus.spider`：Inbox 里（候选未丢弃）来自 Spider（`source_paths` 的 `transport: spider`）的对象数，界面据此在第一批 Spider 对象到来时出示首次向导；`home: { zone, user, stream, defaultFeed, zoneFeed: { feed, name, writer } }`）、`prefs.get` |
| 许可 | `terms.accept {version}` → `{version, acceptedAt}`，存进用户设置 `terms`。只供界面判断是否需要先出示《BuckyOS HomeStation 发布协议》，服务端不据此拒绝发表（Agent 也经 kRPC 发表） |
| 待读 | `reading.list {list?, query, cursor, limit, since?}`（`list` 缺省 `feed`，或 Thread 的 `th-…`，不存在回 `homestation.threads.notFound`；`since`（毫秒）只列在那之后加入这个列表的（自己的发表按发表时间，过滤掉的候选按到达时间）；含 `cards`；`meta: {<objId>: {why?, rule?, corrected_from?, source?, admitted_at?, opened_at?}}`，只列有其中任一项的（列表里的条目都有 `admitted_at`）；`source` 是来源的显示名：Spider 的 `source_title`，否则它经过的 HomeStation 来源的名字（按来源 id、发送者 DID，或抓取时的 `label`），都没有就不给；`admitted_at` 是加入这个列表的时间，`opened_at` 是主人第一次打开它的时间（`admission_history.opened_at`，没打开过不给）；自己的发表只并入 `feed`，见 §5.2）、`reading.summary {query}`（`feed`；`visible` 不含自己的发表）、`reading.opened {obj_id}` → `{opened_at}`（主人打开了 Inbox 或某个列表里的条目，只记第一次；资源还不全在本地的，这时准备并写回 `resources`，见 §5.2；Desktop 在详情页打开时调；别的对象不记，回 `null`） |
| 关注补看 | `candidates.list {cursor, includeRead, limit}`、`candidates.open {objId}`、`candidates.admit {objId}` |
| Inbox 检索 | `inbox.search {query?, since?, limit?}` → `{items: [{obj_id, title, summary, source, source_title, url?, at, published_at, tags}]}`（§5.13） |
| 按来源列出 | `sources.items {source: {kind: 'spider' \| 'homestation', id}, cursor?, limit?}` → `{source: {kind, id, title}, items: [{obj_id, at, lists: [{id, name?}]}], total, nextCursor, cards}`（§5.13） |
| 抓取 | `capture.put {object, spider: {source, source_title, needs, article, url}}` → `{obj_id, state: 'new' \| 'exists' \| 'replaced', replaced: <前一版 ObjId> \| null}`；`capture.held {obj_ids}`（至多 500）→ `{held}`（§5.6） |
| 筛选规则 | `rules.list {list?}` → `{rules}`；`rules.put {rule}` → `{rule, backfilled}`；`rules.delete {id}` → `{ok}`；`rules.test {rule}` → `{hits: [{obj_id, title, source, why, pending?}], total, need_scan}`（§5.13） |
| AI Thread | `threads.list` → `{threads: [{…thread, counts: {items, pending_scan}, keyword_only}]}`；`threads.get {id}` → `{thread, rules, counts, keyword_only}`；`threads.recommended` → `{topics}`；`threads.draft {query?, topic?, lang?}` → `{name, query, keywords, exclude_keywords, sources: [{id, title, from}], criterion, model, preview: {hits, total, need_scan}}`；`threads.create {query, name?, rule: {when, scan?}}` → `{thread, rule, backfilled}`；`threads.update {id, name?, query?}` → `{thread}`；`threads.set_follow {id, follow: <follow> \| null}` 或 `{id, patch: {paper?, last?}}` → `{thread}`；`threads.delete {id}`、`threads.remove_item {id, obj_id}` → `{ok}`（§5.13） |
| 扫描与关联 | `scan.pending {limit?}`；`scan.put {verdicts, seen}` → `{written, admitted}`；`relations.put {relations}` → `{written}`；`events.put {events}` → `{events: [{id, title}]}`（§5.14） |
| 条目与资源 | `item.get {objId, reader?}`、`item.cards {objIds}`、`item.wrapped_body {objId}`（`{state:'ready', markdown, file, images?: {'images/<name>': {object, file?}}}`、`{state:'preparing'}` 或 `{state:'unavailable', reason}`，`reason` 为 `not_shared` 时是来源不让读）、`item.versions {objId}`（§5.8）、`item.retry_resources`、`item.fetch {objId, from}` |
| 评论 | `comments.list {objId, view: local\|author\|collector:<did>, type}`、`comments.set_listing {target, commentId, listed}`、`comments.sync` |
| 发表流 | `published.list {owner, reader, kind, cursor, limit}`（自己的条目带 `zoneFeed: true` 表示已列入汇总列表）、`published.changes {reader, after}`、`published.entries`（Head 调试）。owner 不是自己时远程读取对方发表流：读者为自己时带跨 Zone 会话，否则匿名读取；以第三人的身份读取无法实现，按匿名返回并标 `readerApproximated: true`；非所有者读者的卡片不含 `personal`/`reading` |
| Zone 汇总列表 | `zone.set_listing {entry, listed}`：列入或移出自己的一条公开正文 / 引用转发；无写权限 `homestation.zoneFeed.notWriter`，非公开 `homestation.validation.zoneFeedPublic`，已撤回 `homestation.zoneFeed.withdrawn` |
| 互动 | `interact.like / bookmark {public} / read_later / dislike / repost {objId, on}`、`interact.quote {objId, text, audience, mentions?}`、`interact.comment {objId, text, mentions?}`（`mentions` 是 DID 列表，写进对象的 `mentions`） |
| 条目 | `entry.withdraw`、`entry.edit {entry, input, history: 'public' \| 'private'}`（正文：完整输入，见 §5.8）或 `{entry, text}`（评论、引用转发只改文字），返回新版本 ObjId、`entry.set_audience {entry, audience}`、`entry.retry_delivery` |
| 提及 | `mentions.list {cursor?, limit?}` → `{items: [{objId, at, from}], nextCursor, cards}`，新的在前，游标是上一页最后一项的 `objId`（§5.10） |
| 草稿 | `drafts.save {id?, draft: {mode: 'post' \| 'article', input, scheduleAt?}}` → 草稿；`drafts.list` → 草稿列表（最近修改的在前）；`drafts.get {id}` → 草稿或 `null`；`drafts.delete {id}` → `{ok}`；`drafts.publish {id}` → 发布任务（同 `publish.create`）。草稿：`{id, mode, input, createdAt, updatedAt, scheduleAt?, state: 'draft' \| 'scheduled' \| 'failed', error?, publishKey}`（§5.9） |
| 发布足迹 | `publish.footprint {object?, footprint_id?, audience?}` → `{footprint_id, entry, obj_id, state, created}`。提交完整的 `cyfoot` JSON，已存入本人 HomeStation 的足迹可只传 ID。两者同时提供时必须匹配。服务校验正文和账号 DID，章图和附件须预先用 `object.register` 登记且内容完整。缺省仅本人可见。返回的 `obj_id` 是首次包裹这版足迹的动态 ID，`state` 是入口当前状态。重复调用返回 `created: false`，保留原受众和撤回状态。 |
| 发布 | `publish.create {key, input}`（`input`：`text`、`attachments`、`link {url, title, summary, cover?}`、`article {title, summary, markdown, images: [{name, object}]}`、`cover`（登记过的图片 `cyfile`，写进 `content.cover`，优先于视频取第一张图和链接卡片的封面）、`tags`、`mentions`、`userStatus {preset?, text?}`、`category`、`audience`、`zoneFeed`；`zoneFeed: true` 同时列入汇总列表，只限公开受众，无写权限时在发表前拒绝）、`publish.retry {key}`、`publish.share_capture {capture_id, text, full?, audience?}`（引用转发私人抓取，§5.6；`text` 必填，空的回 `bad_request: homestation.validation.commentEmpty`；`full` 不被允许时回 `bad_request: homestation.share.fullNotAllowed: <reason>`；`audience` 缺省是默认受众；同一条抓取只转发一次，键 `share-<ObjId>`，再调返回已有任务）、`publish.share_target {capture_id}` → `{full_allowed, full_bytes, reason?}`（只给主人：附全文要占的已发表空间与能不能附，`reason` 见 §5.6）、`publish.task {key}`（任务：`{key, stage, entry?, objId?, delivery?, error?, createdAt, scheduledAt?, delayed?}`，后两项只在定时草稿发出的任务上）、`publish.link_preview {url}` → `{title, summary, cover?}`（`cover`：页面 `og:image` / `twitter:image` 取回后存成的 `cyfile`，只收 `image/*`、≤ 5 MiB、10 秒超时，放在 `scratch`，失败就不带）；附件：`object.upload_target {name}` → `{bucketId, key}`（本人 `scratch` 桶里的新 key），SDK 上传时在 finalize 绑定到那里（`auto_bind`），再 `object.register {objId, key, metadata:{name,mime,width?,height?,duration_ms?}}`；不带 `key` 的登记（Agent 的产物）改由调用者自己的会话经 NDM 证明可读。旧 Blob 上传路由已删除 |
| 收藏 | `saved.list {kind: bookmark\|read_later}` |
| 门户 | `profile.get {did?, reader?}`（返回含 `avatar`：本人取自 Message Center 中本人联系人的公开头像，他人取自其公开资料）、`profile.set {name, bio}`、`profile.set_featured {order}` |
| 来源 | `sources.list` → `{sources}`（每项带 `createdAt`；`lastError: {at, since, reason}`；`failingSince`：最后一次成功之后的第一次失败，健康时为 `null`；成功一次清掉 `lastError`）、`sources.resolve {kind: follow\|url, text}`、`sources.follow {resolution}`、`sources.unfollow {sourceId}`、`sources.pause {sourceId, paused}`、`sources.sync {sourceId?}` |
| 偏好 | `prefs.set_mute_rule {rule, on}`、`prefs.set_filter_rule {rule}`、`prefs.set_tag_override {objId, tag, override: remove\|confirm\|to_assisted\|null}`、`prefs.set_default_audience`、`prefs.set_topics`、`prefs.set_collectors`、`prefs.set_comments_open`、`prefs.set_forward_full_text {on}`（引用转发可附全文，缺省开）、`prefs.mark_less_like` |
| 反馈与回执 | `feedback.record {objId, event, value?}`、`consumption.join {target, receiver, action, terms?, joined}`、`consumption.report {agreementId, result?}`、`consumption.list` |
| 评价服务（§6.4） | `eval.evaluate {request}`、`eval.refresh`、`eval.get {id}`、`eval.find {target, profileId?}`、`eval.set_tag_override {target, dimension, tag, action?, replacement?, scope?}`、`eval.overrides {target}`、`eval.changes {since}`、`eval.share {resultId}` |
| 运维 | `admin.run {task: delivery\|pull\|selection\|comments\|friends\|drafts}`（`friends`：同步好友派生关注并对账 `homestation.following`；`drafts`：立即发布到时的定时草稿，返回 `{published}`）、`admin.compact_stream {through}` |

评价服务供其他应用与 Agent 调用（在调用者自己的 HomeStation 上）：调用方的 app id 决定修正的作用域，Desktop/control-panel 与 homestation 为 `global`，其他应用为 `app:<id>`（A65）；`eval.set_tag_override` 可以显式要求 `scope: "global"`。

## 5. 业务规则的实现要点

### 5.1 受众（§4.5）

受众只存在于 `published.audience`。判定：匿名只看公开；关注者受众给已收到有效关注声明的人（好友也算，好友默认互相关注）；好友（`friend_state = friend`）与分组（用户 tag）按读取时的 Message Center 关系（缓存 30 秒，联系人变更事件到达时作废）；指定 DID 按名单；owner 看全部。点赞默认公开；目标受限时，评论、点赞、公开收藏的受众固定为原作者，且不投递收录者；受限对象不能普通转发或引用转发（`repost_blocked:restricted`）。受众调整不签发 Head，只追加 `audience` 变化；扩大后新读者在变化读取里看到该条目，并收到一次 Push。公开收窄为受限时，撤销已发给读者的 `/ref` 令牌。

公开条目的文件附件同时在 `https://<zone>/ndn/<file_id>` 匿名可读（应用对象桶设计 §4.6.5）：`publish_version` 时经 `bucket.provide_public` 提供（`requested_by` 是 owner，要求 owner 持有整棵对象树；Station 自己产生的字节如长文正文、网页快照没有这个证明，只留在 `/objects/<id>/content`），条目撤回或受众收窄时 `bucket.withdraw_public`，启动时 `reconcile_public_provision` 对账。

### 5.2 待读管线（§8）

1. **候选**：Push 自好友 / 已关注者、关注对象的 Pull、收录者、订阅抓取形成候选，同一 ObjId 一行、来源路径合并（A01）。好友或关注者的正文评论、普通转发、引用转发也进入候选；点赞类不进入。
2. **筛查**：规则档案评价 `topic`、`generation_method`、`quality`、`ad`；有效标签 = 作者标签 + 评价判断 + 用户修正；已撤回的丢弃；过滤规则命中的记为 `filtered`（保留推荐理由，查询时可显式查看）。
3. **打分**（可替换）：好友 3、关注 2.5、订阅 1.5、收录者 1；每个订阅 Topic 命中 +1.5；每小时 −0.05（最多 −2）；本地行为偏好 −2…+1。≥1 才入选，每轮最多 `admission_batch`（12）条。
4. **准备**：私人抓取的链接卡片先做快照；按 ObjId 从发表者、推送者或收录者获取被包裹对象、媒体与封面，chunk 按 ChunkId 校验后存入本地；目录及 ChunkList 依赖递归准备，累计缺失内容超过预取预算（32 MiB）时记为 `reachable`。封面缺失不阻止入列。取不到时候选退回 `not_selected`（理由 `resources_unavailable`），隔一段时间再试（#948）：首次 1 分钟，每次失败翻倍，最长 1 小时；等待期间不占每轮的 12 个名额。发表者（转发时也包括被转发动态的发表者）恢复可达、拉到或推来新内容时，下一轮提前多试一次，仍失败则按原定时间再试，不计入翻倍；所有者打开或重试成功时等待结束。等待只记在内存，服务重启后各再试一次。后台重试不区分“暂时离线”和“明确拒绝”：拒绝也可能是误判（#947），按上限重试即可。区别只记在状态里：问过的每个来源都明确拒绝（`hs-reason: not-readable`）时记 `denied`，只要有一个离线、出错或回答字节不存在就不记。
5. **复查与入列**：带正文重新评价、复查过滤，通过后写入待读列表并记录首次入列时间。列表按发表时间排序（新的在上）：`order_key` 取 `iat`，但不晚于到达时间，发表者写一个将来的时间也顶不到最上面；同一批补拉进来的条目因此保持原有先后，和入选的轮次、先后无关（#797）。待读窗口默认 300 条，超出部分移出窗口，入列历史保留（A39）；窗口已满时，比窗口里留下的都旧的候选不入列（`not_selected`，理由 `older_than_window`），留在关注补看里。

**分列表**（2026-11-29）：`reading` 按 `list` 分开，`feed` 是默认 Feed，上面的打分是它的内置规则；每个 AI Thread 一个 `th-…`。窗口 300 条只管 `feed`，每个 Thread 至多 500 条，同样按发表时间排序、超出删旧的，比留下的都旧的不收进。其他规则（§5.13）在每轮打分之后过一遍新候选。

**Thread 条目的资源**（2026-12-25，#928）：Thread 入列不准备资源（一次回填可以收进几百条，逐条预取会占满网络和磁盘），`resources` 先记 `reachable`，按需分三步取得，都不改对象、不进默认 Feed：

1. **列卡片**：主人的卡片（`reading.list`、`item.get`、`item.cards` 等）引用的文件在本 Station 没有记录时，从本 Zone 的 named store 读入描述，不访问网络。Spider 抓来的图片因此直接带 `file`。
2. **读文件**：主人读 `/home/<user>/objects/<id>` 及其 `/content`、`/ref`、`/save`，本 Station 没有这个文件或目录的记录时，只有它被本 Station 持有的 Feed Object 引用，才从 named store 或该对象的来源（发表者、推送者、收录者）取回；没有被引用的仍是 404。好友的图片在第一次显示时才取，取到之前卡片没有 `file`（没有宽高）。其他读者仍只按授权判定（A32），不触发取回。
3. **打开条目**：`reading.opened` 对还不全是 `local` 的条目做一次 §8.3 的准备，把结果（`local` / `reachable` / `unavailable` / `denied`）写回；字节已不存在的在这时变成 `unavailable`，来源不让读的变成 `denied`，界面分别说明。

“不看”与过滤规则在读取时计算，改规则立即生效；修改过滤规则或标签修正后，被过滤的候选重新参与筛选（A56）。待读查询：`filter`（`all`/`following`/`images`/`videos`/`longform`/`news`）、`topicId`、`search`（在整个视图上搜索标题、正文、作者、原作者与被包裹内容）、`showFiltered`。

**自己的发表**（2026-11-29，推翻 v0.6 的“自己的发表不进待读”）：`reading.list` 在读取时并入本人有效的正文、普通转发和引用转发（当前版本，最近 `reading_window` 条），按发表时间（条目的 `created_at`）和其他条目一起排序，刚发的立即在顶部；推荐理由 `{code: 'own', text: 'You posted this', refs: []}`，`filteredBy` 为空。它们不计入 `reading.summary` 的 `visible`（未读）和隐藏计数，不受过滤规则、“不看”与打分影响；`images` / `videos` / `longform` / `news`、Topic 和搜索照常筛选，`following` 不含它们。评论、点赞、公开收藏不并入。不写 `reading` 表，游标照旧是上一页最后一项的 ObjId。

关注补看：保留期（14 天）内、来自有效关注或好友、未撤回、未被不看与过滤规则命中、从未入列的候选；`openCandidate` 绕过评分按需准备并记录阅读时间，默认视图不再出现（A38）。

### 5.3 评价服务（§6）

- **目标**：`identity`（DID）；`content` 的 `object_id`、`object_path`（`https://` 入口路径、本 Zone 别名 `obj://homestation/home/...` 或门户链接，先取得并验证 Head，固定当前版本）或 `root_object_id + inner_path`（JSON Pointer；成员是 ObjId 时固定为该对象，否则按“根 + 路径”评价，作用范围 `part`）。路径不存在、已撤回或解析失败返回 `state: unknown` 与 `failure`，不作负面判断（A62）。缺本地对象时向入口发表者取证。
- **维度**：内容评价有 `topic`、`person`、`place`、`generation_method`、`quality`、`ad`。作者标签按前缀归维度（`person:` / `place:` 归人物、地点，其余是话题），自动推断话题时跳过人物和地点（Topic 的标签可以是 `place:…`，按有效标签直接匹配）。规则档案的人物推断：本人 Message Center 联系人的名字出现在正文里，记为推断的 `person:<名字>`（置信度 0.6）；地点只有作者声明，不从照片定位反查（没有离线地理数据）。模型档案按提示词给出 `person:` / `place:` 标签，保留大小写。
- **档案**：`rules`（修订号 `rules-2`）与 `model`（AICC `helper.llm_chat`，修订号 `model-1:<逻辑模型>`，需在 settings 配置 `evaluation_model`）。规则档案只在有证据时下判断：作者声明为 `declared`，规则推断为 `inferred` 并带置信度与依据；没有证据的维度列入 `unknown_dimensions`。
- **复用**：同一目标键、档案与修订号、维度覆盖、未超过 `max_age` / `refresh_after` 时复用；`refresh` 生成新记录，并以 `supersedes` 链接旧记录。
- **修正**：`add`/`remove`/`replace`/`confirm`，作用域为 `global` 或 `app:<id>`；修正不改评价记录，自动重算不会覆盖修正（A53）。变化流 `eval.changes` 记录新结果与修正。
- 异步请求（`async: true`）先入任务队列，由后台执行，经 `eval.get` 查询。

### 5.4 评论与统计（§12–§15）

- 每条评论的来源（push / pull / 作者列表 / 收录者 / fetch）都记录在 `comment_sources`。评论到达作者节点时，若作者开放评论就自动加入作者列表；作者可用 `comments.set_listing` 移除。
- 视图：`local`（全部已验证记录）、`author`（作者节点：作者列表；其他节点：来自作者列表的记录）、`collector:<did>`。`comments.list` 返回当前版本及更早版本的记录，旧版本标 `onOldVersion`。
- 统计只针对精确版本：正文评论与引用转发按逻辑发表（入口）计数，点赞 / 普通转发 / 公开收藏按互动者去重，撤回的不计，冲突的计入 `contested`；作者视图返回的数字只作为 `claimed` 展示（A22）。
- 追踪：参与过的讨论（评论、互动、引用）定时 Pull 作者视图与收录者视图，保存视图快照；只有两次**完整**快照之间消失的记录才标 `authorRemoval: observed`（A16）。

### 5.5 来源与关注（§7.6、§7.7）

- Follow：`sources.resolve {kind: follow}` 只接受 DID（不是 DID 返回 `homestation.validation.did`），名称取自 Message Center 联系人；按名称找人由前端调用 Message Center 的 `contact.lookup`。读取对方 `/home/<user>/profile` 补充名称；已知没有 HomeStation 的身份返回 `homestation.follow.noHome`；建立来源后发表关注声明并投递，变化读取同步对方发表流（首次用展示读取回填）。
- 好友：Message Center 中 `friend_state = friend` 且未拉黑的联系人（含同 Zone 用户）派生 `friend` 依据并发表关注声明，没有 HomeStation 的好友跳过；好友解除后移除该依据，没有其他依据时撤回关注声明并删除来源（A36）。同步在服务启动时做一次，之后每当 Message Center 发出该用户的联系人变更事件（kevent `/obj/msg-center/owners/*/contacts/changed`，一秒内的连续事件合并处理）时重做，不再每小时轮询。只有好友依据的来源不能单独取消关注，返回 `friend_basis`，界面引导改用“不看”。
- Zone 关系：`zone` 依据与 `friend` 同类（系统派生、`sources.unfollow` 返回 `zone_basis`）。Agent 关注它的主人与同 Zone 的其他 Agent，人关注自己名下的 Agent；期望集合之外的 `zone` 依据被移除，没有其他依据时撤回关注声明并删除来源。在服务启动、用户集合变化（§1）与 `admin.run friends` 时重做。主人 → Agent 还会经 Message Center 的 Agent 联系人（`friend_state = friend`）得到 `friend` 依据，两种依据并存。
- 我关注的人：以主动依据（`active`）关注某人时，给该联系人加应用 tag `homestation.following`（Message Center `contact.update_tags`，联系人不存在时以陌生人创建；需要 RBAC `obj://msg-center/contact_tags/homestation` 的 write），取消主动关注时移除；好友派生的关注不打这个 tag。`sources` 表是关注的真相源，tag 只是投影：写失败只记日志；服务启动、每次联系人变更事件与 `admin.run friends` 时按 `sources` 对账，只写差异。
- URL：先探测是否是 HomeStation 页面（`/homestation/<user>` 或 `/home/<user>/…` 取该用户的 `/home/<user>/profile`；`www.`/`homestation.` 短域名或 Zone 根的 `/` 取 `GET /home/` 的默认发表流；`profile.did` 给出 DID；汇总列表不按人关注），再识别 RSS/Atom 或网页声明的 feed，否则作为网站链接卡片来源；这些来源的通知状态为 `unsupported`（A45）。

### 5.6 Spider（§5.6）

RSS/Atom 条目与网页形成**私人抓取**：owner 名义、无入口、仅本地可见的链接卡片，每个 URL 只抓一次（网站来源在卡片变化时更新）。入选时抓取页面快照（`text/html` FileObject）并以包裹快照的新本地对象替换原卡片。抓取不携带也不保存 Cookie 等会话凭据。

**引用转发**（`publish.share_capture`，2026-11-29，TODO §4.7、K11）：私人抓取（RSS、网页、Spider）只能带自己的话转发，不能原样分享。原抓取 `local_only`，别人读不到，所以卡片放在转发对象里：

- 转发是一条 `post`（不是 `comment_type: quote`：引用要包裹一个读者能读的目标），自己的入口 `feed/@/clip-…`：`content.text` 是用户的话；`content.type` 是 `link`；`title` 取抓取的标题（没有时取原文主机名），`summary` 截到 200 字（超出时前 199 字加 `…`），`cover` 原样；`link` 是抓取的 `link`，没有时是 `source.original_url`；`source` 原样，`name` 是来源名（抓取已有的 `source.name`，否则 Spider 的 `source_title` 或 HomeStation 来源的名字）；`tags` 原样。缺省不带 `wraps`、`media`。
- `full: true`：另带抓取的 `wraps` 和 `media`，抓取是长文时 `content.type` 是 `article`。它们和封面一起绑进 `published`，按实际大小占已发表空间。
- 附全文要 `publish.share_target` 允许，`reason`：`no_full_text`（抓取没有包裹）、`unavailable`（包裹或插图不在本 Zone）、`disabled`（设置 `forwardFullText` 关着）、`quota`（`published` 桶自己的上限或用户池在执行时剩余空间不够）。`full_bytes` 是 `wraps` 加封面以外的插图的大小（`cyfile` 的 `size`、`cydir` 的 `total_size`）。配额读不到时不挡，桶写入时自己拒绝。
- 接收方看到的是转发者的话和卡片（`verification: wrapper_only`，投影带 `sourceName`），点卡片去 `link`；没附全文时读不到原文，抓取本身仍只有主人可读。转发与抓取的关系记在 `capture_shares`（`item.get` 的 `sharedAs`）。

**Spider 的抓取**（`capture.put`，2026-11-29）：主人的 Agent（`site sync`）把 PSP §3.4 的外壳送进 Inbox。校验 `validate_feed_object`，`publisher` 是主人、没有 `entry`、规范 JSON ≤ 64 KiB；`spider.needs` 是 `http | browser | login`，`article` 是 16 位十六进制，`url` 是 http(s)。存法同私人抓取（`local_only`、`verified`、`private_capture=1`，`objects.origin = spider`），`source_paths` 记 `{transport: 'spider', source, source_title, needs, article, url}`；正文在包裹的文本文件里时，前 4000 字补进 `feed_index.text` 供规则匹配。只进 Inbox、不加分：没有规则就进不了 `feed`。
- **随附的名词**（2026-12-04）：外壳 `wraps` 一个 `cyprod`/`cyorder`/`cyevent`/`cymail`/`cyfoot` 时，`capture.put` 的 `wrapped: { obj_type, object }` 带上它：`obj_type` 是这五种之一，`object` 按《CYFS 标准对象》对应一章校验（规范形式），算出的 ObjId 必须等于 `wraps`，`content.type` 与 `wraps` 的对应由外壳的校验管。名词和外壳在同一个事务里存（`local_only`）；已经在本地的名词可以不再随附，不在本地又没带时拒绝（`homestation.capture.wrapped`）。搜索文字（`feed_index.text`、规则匹配、`inbox.search`）补上名词的主要字段：商品名和品牌、活动名和地点、订单里的商品名、邮件主题和发信人、足迹标题、笔记和地点。活动和足迹的 `place.geo` 可以使用浮点数。
- 同一个 ObjId 再送：`exists`，什么都不改。
- 带 `base_on` 且前一版在本地（`replaced`）：前一版的候选标 `dropped/replaced`、写 `replaced_by`；它在哪些列表里，新版本就以同样的 `order_key` 替换它并标 `corrected_from`；前一版入列过的，新版本的候选也是 `admitted`；关系、事件成员和扫描结论转到新版本。前一版不在本地时按 `new` 处理，`replaced` 为 `null`。
- `capture.held`：还在某个待读列表里，或被收藏、稍后读、点赞的 Feed Object，以及它们的卡片显示的对象：`cover`、`media`、`wraps`，被包裹或被评论的那条动态和它的这几项。`obj_ids` 可以是动态，也可以是图片等文件。Spider 每天清理时跳过它们。HomeStation 不另外绑定图片卡用到的 Spider 图片，由 Spider 在删除前来问（#933）。
- 列表里的对象不随候选保留期删掉候选行（来源路径留着显示出处）。

### 5.7 Zone 汇总列表与默认发表流（架构 §4.6）

- **存储**：Zone 级数据库 `zone.db`：`zone_feed`（入口、用户、发表者、`iat`、是否列入、列入时间）与 `zone_changes`（`listed`/`unlisted`/`head`/`audience`）。汇总列表本身不存对象、不签名。
- **列入**：发表时 `input.zoneFeed` 或之后 `zone.set_listing`。条件：调用者有写权限、条目是自己的 `post` / `quote`、公开受众、当前未撤回。
- **变化**：发表者的 Station 在签发新 Head（编辑、撤回、再次激活）或调整受众时通知汇总列表，已列入的条目追加一条变化。
- **读取**：展示读取按 `iat` 倒序遍历列入的条目，逐条交给发表者的 Station 判定读者能否看到（受众、未撤回），条目与随附对象与个人发表流相同；变化读取返回各条目的当前 Head（撤回的 Head 也返回）。读者对每个条目按其发表者验证。
- **写权限**：服务设置 `zone_feed_writers`（用户名列表，`*` 为全部）；未设置时为 `type` 是 admin / root / user 的用户。
- **默认发表流**：服务设置 `default_feed`（用户名或 `~zone`）；未设置或指向不存在的用户时为 Zone owner 的发表流。`GET /home/` 与 `portal.home` 返回它。
- **页面地址**（Desktop）：`/homestation`（自己的 HomeStation，需登录）、`/homestation/<user>`、`/homestation/<user>/<key>`、`/homestation/~zone`（门户，登录可选）；`www.<zone>/` 与 `homestation.<zone>/` 的 `/` 打开默认发表流，页面链接指向 Zone 主机。网关把 `homestation` 主机与 `www` 一样交给 Desktop（control-panel），scheduler 把 `homestation` 列为保留主机名。

### 5.8 编辑与历史（E2–E5）

- `entry.edit {entry, input, history}`：`input` 是发布输入去掉 `audience` 和 `zoneFeed`（`text`、`attachments`、`link`、`article`、`cover`、`tags`、`mentions`、`userStatus`），按发布同样的规则校验（正文 ≤ 2000 字等）并用同一个函数构造新版本：内容类型可以变，入口、发表种类、评论目标和条目的 `category` 不变；共享抓取的 `source` 保留。新附件随版本绑进 `published`。只有正文（`post`）用这个形态，评论和引用转发用 `{entry, text}`。
- `history: 'public'`（默认）：新版本 `base_on` 上一版。`'private'`：不写 `base_on`，被替换的版本只给 owner：设置里记 `hidden:<ObjId>`，按条目重算读取授权（Head 与仍提供的版本，§3.3），解绑它的 `entries` key 和只有它用到的文件，撤回这些文件的 `/ndn/` 提供与读取令牌，取消还没投递出去的这一版。读者手上已有的副本收不回，读者仍保留它们。
- 编辑沿该条目此前的接收方、当前受众、收录者和新增的被提及者投递，从不触发按通知删除（§5.11）。
- `item.versions {objId}` → `[{objId, version, iat, held, current, hidden?}]`，旧的在前，`iat` 为毫秒，`version` 是在这个列表里的序号。owner：条目的全部版本，不再提供给别人的标 `hidden: true`。读者：自己持有的版本（`held: true`），再从最新的持有版本沿 `base_on` 向作者取（至多 32 步）作者仍提供的更早版本（`held: false`，只读不存，要看可用 `item.fetch`）。读者收到新版本时不释放已持有的旧版本：`objects` 表里的版本对象不随待读窗口淘汰。

### 5.9 草稿与定时发送（P4、P5）

- 草稿存在用户 `settings` 的 `draft:<id>`（`id` 由服务生成，`d-…`），值是草稿 JSON：`{id, mode, input, createdAt, updatedAt, scheduleAt?, state, error?, publishKey}`；`publishKey = draft-<id>`，同一个键永远不产生第二条动态。不改 schema。
- `drafts.save`：输入可以不完整，只校验已有的部分（字数、附件个数、长文长度与图片个数、标签、提及、状态、受众）和它引用的对象已经登记过；带 `scheduleAt` 时要求输入完整可发（同 `publish.create` 的校验）。草稿引用的每个对象（附件、长文插图、封面、链接封面）绑在本人 `published` 桶的 `drafts/<id>/<n>`，草稿存在期间不受 `scratch` 7 天的限制；改存时多余的 key 解绑，删除或发出后全部解绑。
- 定时发送不另开调度：投递循环（`delivery_loop`）每一轮先发布到时的草稿，等待时间不超过下一个草稿的到期时间（至少 1 秒）；单机与测试可用 `admin.run {task: drafts}`。到时以草稿的 `publishKey` 调发布任务，`iat` 是实际发布时间；成功后删掉草稿，任务输入里记 `schedule {scheduledAt, delayed}`，`publish.task` 等返回 `scheduledAt`，比计划晚 60 秒以上发出的带 `delayed: true`（关机或离线期间错过的，启动后第一轮补发）。失败时草稿留下，`state: 'failed'`、`error`，并给用户发一条通知（§5.12）；用户再保存或 `drafts.publish` 时重来。

### 5.10 提及（P10）

- 发表方：`publish.create`、`entry.edit` 的 `mentions` 与 `interact.comment` / `interact.quote` 的 `mentions` 去重后写进对象的 `mentions.dids`。投递时另加被提及者中当前受众允许读取的人（按该人此刻的关系判断受众，§5.1），从不因此扩大受众；界面负责在被提及者不在受众里时提示。
- 接收方：带 `mentions` 且含本人的对象，即使发送者不是好友或关注对象也准入（§3.4），但不因此成为候选，进不进待读仍按关注和准入规则。无论经 Push 还是取回到达，都记入 `settings` 的 `mention:<条目>`（没有条目时 `mention:<ObjId>`）：`{objId, at, from}`，并通知用户一次；同一条目的新版本只把记录换到较新的版本，不再通知，所以编辑只通知新增的被提及者。

### 5.11 撤回后删除副本（L7，架构 §16.4）

收到关注内容（`feed` 命名空间的正文、评论、引用转发）的撤回 Head，或对象在撤回之后才到达时，删除本地缓存的这条内容，不论它在待读、候选、私有收藏还是稍后再看里：解绑各版本在 `following-entries` / `following` 的副本（含转发包裹它时的 `<转发>/<版本>` 与 `<转发>/<文件>`），`objects` 里各版本的正文换成占位（只留 `kind`、`comment_type`、`publisher`、`iat`、`nonce`、`entry`、`references`、包裹的 Feed Object 与 `base_on`，去掉签名形式），`feed_index` 清空正文与标签，其他对象不再引用的附件描述也删除。卡片、收藏记录（`personal`）和待读行保留，显示为已撤回。撤回之后不再为它准备资源，`release_following` 的保留条件也排除已撤回的条目。互动键入口（点赞、公开收藏、普通转发）可以再次生效，不删除；编辑不触发删除。

### 5.12 通知

服务模式经 msg-center System Notify 的 `notify.send`（`NotifySendReq::notice`，`frame` 组可写 `obj://msg-center/notify`，按服务会话调用，类别由 msg-center 推为 `app`）发给该用户，`source.link = /homestation`：被提及（`mention:<ObjId>`）与定时草稿发布失败（`draft-failed:<id>:<计划时间>`，作幂等键）。单机模式与测试没有 System Notify，通知不发；Agent 的主页也不发。

### 5.13 筛选规则与 AI Thread（2026-11-29）

- **规则**存在用户设置 `user_settings.rules`（至多 200 条）：`{id: 'r-…', list: 'feed' | 'th-…', when: {sources, publishers, tags_all, tags_any, keywords_any, exclude_keywords, within_days}, scan?: {criterion}, by: 'wizard' | 'agent' | 'user', rev, updated_at}`。`id` 没给时生成；`list` 必须是 `feed` 或已有的 Thread（`homestation.rules.noSuchList`）。
- **`when`**：空的字段不参与，非空的同时满足才命中；全空的拒收（`homestation.rules.emptyWhen`）。
  - `sources`：Spider 的 source id 或 HomeStation 的来源 id，对照候选 `source_paths` 的 `source` / `subscription_id`；`publishers` 是 DID；`tags_all` / `tags_any` 按有效标签，不分大小写。
  - `keywords_any`、`exclude_keywords`：在标题、摘要、正文前 4000 字（`feed_index.text`）和有效标签上做不分大小写的子串匹配。
  - `within_days`：1–365，缺省 30，按对象的 `iat`。
- **`scan`**（`criterion` 至多 500 字）：还要求这条规则当前 `rev` 的扫描结论是命中，即有效标签 `scan:<rule id>`，落在 `scan_verdicts`。`when` 或 `scan` 变了 `rev` 加一，旧 `rev` 的结论删掉。
- **何时匹配**：`run_selection` 每轮打分之后，对保留期内还没被规则看过的候选（`candidates.matched_at` 为空）过一遍全部规则；`rules.put`、`threads.create` 对 Inbox（未丢弃的候选，至多最新 2000 条）和所有列表里的对象回填；`scan.put` 写回命中后，对这些对象重新匹配带 `scan` 的规则。
- **去处**：`feed` 的命中照默认 Feed 入列（准备资源、复查过滤），推荐理由 `{code: 'rule', text: <why>, refs: [{kind: 'rule', id, label}]}`。Thread 的命中直接写进它的列表，不准备资源（显示和打开时按需准备，§5.2），理由另带 `{kind: 'thread', id, label}`。两者都记 `reading.rule_id`、`reading.why`（扫描的一句话，或命中的关键词、来源名、标签）。规则不改候选的 `selection`，所以 Thread 的规则不影响默认 Feed 的收录。
- `rules.test`：现在满足 `when`、且没有被扫描判为不符的对象，等扫描的带 `pending: true`，至多 50 条；`total` 是总数，`need_scan` 是其中等扫描的。只有规则 id 已存在且条件没变时才计已有结论。不写任何东西。
- `rules.delete`：已收进列表的不动，它的扫描结论删掉。
- **AI Thread** 存在 `user_settings.threads`（至多 50 个）：`{id: 'th-…', name, query, created_at, updated_at, follow}`，`follow` 为 `null` 表示没交给 Agent。
  - `threads.create`：同时建第一条规则（主人建的 `by: wizard`，Agent 建的 `by: agent`）并回填。
  - `threads.delete`：Thread、指向它的规则与结论、它的列表和负例一起删，`feed` 不动。
  - `threads.remove_item`：移出列表，记进 `negatives:<thread id>`（`[{obj_id, title, at}]`，至多 200 条）；这个 Thread 的规则不再收它，`scan.pending` 把最近 10 条的标题带给扫描。
  - `counts.items` 是列表条数；`counts.pending_scan` 是满足它某条带 `scan` 规则的 `when`、还没有结论、也不在列表里的对象数。`keyword_only`：主人在本 Zone 没有 Agent，没有扫描。
- **持续跟进**（2026-11-30，画报单 §3.2、契约 C3）：Thread 交给主人的 HomeStation Goal 出画报，设置在 `thread.follow`：

  ```json
  { "mode": "issue", "template": "morning", "kind": "reading",
    "schedule": { "cron": "0 7 * * *", "timezone": "America/Los_Angeles" },
    "prefs": "Mostly the games, less gossip",
    "paper": { "workspace_id": "ws-…", "folder": "/surfaces/dodgers/" },
    "last": { "at": 1764514800000, "key": "2026-11-30-0700", "canvas_id": "…", "url": "https://…", "title": "…" },
    "since": 1764400000000 }
  ```

  - `mode`：`issue`（每次一张，按 `schedule` 出刊）或 `living`（一直用一张）。`template` 是画报模板的名字（1–64 个 `a-z`、`0-9`、`- _ . #`），HomeStation 不维护模板清单。`kind`：`reading` / `work` / `private`。
  - `schedule`：`issue` 必须有，`living` 不能有。`cron` 是 5 段数字 cron（每段是 `*`、`n`、`a-b`，可带 `/步长`，可用 `,` 连接；分 0–59、时 0–23、日 1–31、月 1–12、周 0–7），不收名字（`MON`）和 `@daily`；`timezone` 是 IANA 时区名，只查形状（`UTC`、`Asia/Tokyo`、`America/Argentina/Buenos_Aires`、`Etc/GMT+8`），不对照时区库。
  - `prefs`：可选，去掉首尾空白后至多 500 字，空的不存。
  - `paper`：画报在哪里，Goal 第一次出版时写回；`workspace_id` 1–128 字、`folder` 1–512 字。
  - `last`：最新一期（`issue`）或上次更新（`living`）；`at` 毫秒，`key`、`canvas_id` 1–128 字，`url` 可选（http(s)，至多 2048 字），`title` 可选（至多 200 字）。
  - `since`：开始跟进的时间，HomeStation 写；调用方给的忽略。
  - 未知字段拒收；形状不对回 `bad_request: homestation.threads.follow.<字段>: …`（枚举值或多余字段不对时是 `parameter follow: …`）。
  - `threads.set_follow {id, follow}`：整个替换（主人在 Thread 页保存，或对话里 Agent 代主人设置）。`follow: null` 是停止跟进；已有的画报不动。一直在跟进时 `since` 保留，停过以后再开始重新计。
  - `threads.set_follow {id, patch: {paper?, last?}}`：Goal 写回，给了的那项整个替换、合并进已有的 `follow`，至少给一项。`follow` 为空（主人已停止）时回 `conflict: homestation.threads.notFollowed: <id>`，不会让停了的 Thread 复活。
  - 两种都回 `{thread}`，Thread 不存在回 `not_found: homestation.threads.notFound`，`follow` 和 `patch` 都给或都不给回 `bad_request`。写完 `ui.versions` 的 `threads` 加一。`threads.list`、`threads.get` 原样带出 `follow`。
- **Inbox 检索** `inbox.search {query?, since?, limit?}`（画报单 §3.3）：在 Inbox 里找，即没丢弃（`selection != 'dropped'`）、现在不在任何待读列表里的候选。按到达时间新的在前，至多看 `since` 之后最新到达的 2000 条；`query` 按空白分词，每个词都要在标题、摘要、正文前 4000 字（同规则的 `feed_index.text`）或有效标签里出现（不分大小写的子串），不给就是全部。`limit` 缺省 20，至多 100。每项 `{obj_id, title, summary（至多 500 字）, source, source_title, url?, at, published_at, tags}`：`source` 是 Spider 的 source id 或 HomeStation 的来源 id，都没有时是发布者 DID；`source_title` 是来源的显示名；`url` 是对象的 `link`，没有时取 `source.original_url`；`at` 是进 Inbox 的时间（毫秒），`published_at` 是对象的 `iat`（毫秒）；`tags` 是有效标签（含 `topic:<thread id>` 这类 Goal 打的标签）。
- **按来源列出** `sources.items {source: {kind, id}, cursor?, limit?}`（2026-12-02）：一个来源在 HomeStation 里的全部对象，不论还在 Inbox 里，还是已进了哪个待读列表。Desktop 从「Agent 浏览器」的源站列表点一行，就是用它看这个源站的全部 Feed。
  - **来源怎么认**：来源 id 不在 FeedObject 里（外壳的 `source` 只有 `kind`、原文网址、作者、来源名和 `section`，PSP §3.4），只在候选的 `source_paths`。`kind: 'spider'` 认 `capture.put` 记的 `{transport: 'spider', source: <Spider source id>, …}`（`_found` 也是一个来源）；`kind: 'homestation'` 认 HomeStation 自己的来源取回时记的 `{transport: 'pull', subscription_id: <来源 id>, …}`。规则的 `when.sources` 看的是同一处，只是它不分两种。
  - **范围**：这个来源的候选里没丢弃的（`selection != 'dropped'`），加上已在某个待读列表里的（不论 `selection`）。候选保留期清掉的不在内（列表里的不随保留期清掉，§5.6）。不按“不看”、过滤规则和 `within_days` 隐藏。
  - **顺序与翻页**：按进 HomeStation 的时间（`arrived_at`）新的在前，同一时刻按 ObjId。`limit` 缺省 20，至多 50；`nextCursor` 是不透明的字符串，翻页时原样带回，没有下一页时为 `null`。`total` 是这个来源现在的条数。
  - **每项** `{obj_id, at, lists}`：`at` 是进 HomeStation 的时间（毫秒）；`lists` 是它现在所在的待读列表，`feed` 是 `{id: 'feed'}`，Thread 是 `{id: 'th-…', name}`，`feed` 在前，空数组表示只在 Inbox。`cards` 是本页的卡片（同 `reading.list`）。
  - **`source.title`**：Spider 取这个来源最近到达的那条路径的 `source_title`；HomeStation 取来源的名字（来源已删时取路径的 `label`）；都没有时为 `null`。
  - `kind` 不是这两种回 `bad_request: homestation.sources.kind`，`id` 为空回 `bad_request: homestation.sources.id`，游标认不出回 `bad_request: homestation.sources.cursor`。没有这个来源时返回空列表，不报错。只给主人：不在 Agent 白名单里（Agent 要找材料用 `inbox.search`）。
- **推荐向导** `threads.draft {query?, topic?, lang?}`，不写任何东西：
  - `topic`：推荐清单 `src/tools/buckyos-agent/site-sources/recommended.json`（`include_str!` 编进服务）里的话题。关键词取各语言的合集，来源取话题的 `sources`，名字按 `lang`（缺省 `en`），`model: false`。
  - `query`：调一次模型（`helper.llm_chat`，`json_schema` 响应 `{name, keywords, exclude_keywords, sources, criterion}`）。提示词要求关键词放宽到同义词、人名队名的常见写法和来源语言里的写法；可选的来源是 Inbox 里见过的 Spider 来源、推荐清单的来源和 HomeStation 自己的来源，未知 id 丢掉。模型是服务设置 `evaluation_model`，没有时用 `llm.chat`；单机模式没有模型。没有模型或回答不可用时只从原句取关键词（拉丁词 3 个字母以上、中日文片段），`criterion` 用原句。
  - `keyword_only` 时 `criterion` 为 `null`。`sources` 每项 `{id, title, from: 'spider' | 'homestation'}`。`preview` 是对拟出的规则（关键词、排除词、来源，有 `criterion` 时带 `scan`）跑的 `rules.test`。
- `threads.recommended` → `{topics}`：推荐清单的 `topics` 原样返回。

### 5.14 Inbox 扫描、关联与事件（2026-11-29）

HomeStation Goal 的作业 `hs-scan` 经 §4 的 Agent 调用来做。

- `scan.pending {limit}`（至多 30）返回两类对象，新的在前：
  - 满足某条带 `scan` 规则的 `when`、没有它当前 `rev` 的结论、也不在它列表里的，`rules` 是缺结论的规则；
  - 保留期（14 天）内还没做过关联分析的候选（`candidates.related_at` 为空），`relate: true`。
  - `items[]`：`{obj_id, title, summary, text（正文至多 1500 字）, source, tags, at（毫秒）, rules, relate}`。`rules[]`：`{id, rev, criterion, negatives}`。`context`：最近 14 天的事件（至多 50 个）和候选标题（至多 100 条）。`pending` 是两类合计。
- `scan.put {verdicts: [{rule_id, rev, obj_id, hit, why}], seen}`：`rev` 不是规则当前版本的忽略；`seen` 记为做过关联分析；写完对命中的对象重新匹配，`admitted` 是因此收进列表的条数。
- `relations.put {relations: [{a, b, kind, why}]}`：`kind` 是 `same_event | follow_up | rebuts | same_story_revised`；`a`、`b` 是 ObjId，相同的跳过；同一 `(a, b, kind)` 覆盖。
- `events.put {events: [{id?, title, summary, members: [{obj_id, adds}]}]}`：没给 `id` 时生成 `e-…`；成员记成 `in_event` 关系（`a` 是对象，`b` 是事件 id，`why` 是 `adds`），已有成员保留；每人至多 500 个事件，超出按 `updated_at` 删旧的及其成员。
- 对象被更正时，关系、事件成员与结论转到新版本（§5.6）。花园的 `events.json` 和以后的“相关报道”读这里（`scan::list_events`、`scan::relations_of`）。

## 6. 持久数据

格式、桶、key 方案与谁绑定见《HomeStation Durable Data Schema》（同目录）。要点：

- **一个 RDB Instance**：rdb_mgr 实例 `homestation-main`（scheduler `add_homestation()` 登记，schema `buckyos_api::HOMESTATION_RDB_SCHEMA_SQLITE`，`meta.schema_version = 4`），所有用户的表都以 `owner`（用户名）开头，Zone 汇总列表（§5.7）也在同库。单机模式是 `<data-dir>/homestation-main.db`。
- **对象与字节在 Zone named store，保留经用户桶**：`user/homestation/<user>/entries`（本人条目各版本，documents）、`published`（这些版本的附件，documents，key `<namespace>/<entry key>/<version>/<n>`，撤回 = 解绑；草稿引用的对象在 `drafts/<id>/<n>`）、`following-entries` / `following`（别人动态与附件的预取副本，ambient，带 `origin`，离开待读 / 候选 / 收藏后解绑）、`scratch`（上传、长文正文、网页快照，temp 7 天）、`spider`（Spider 库，app_data，8192 MiB）、`cache`（派生物，声明未用）。读取授权仍按各用户的 `object_grants`。
- RDB `objects` 是本地已验对象缓存（含签名 JWT，供投递与同步读取）；本人发表的版本另以规范 JSON 绑定在 `entries`。
- 处于开发期，格式变化直接升版本、不做迁移；旧的 `users/<user>/homestation.db`、`zone.db`、单机 `chunks/` 不再使用。

| 表 | 内容 | 分类 |
| --- | --- | --- |
| `objects`、`feed_index` | 已获取的命名对象（含签名形式、签名者、是否仅本地）及 Feed Object 索引 | 持久；内容可按策略淘汰 |
| `heads`、`entry_versions` | 每个入口的最高 seq Head、冲突、受限标记与档位；已知版本 | 持久，不随内容淘汰（§16.6） |
| `published`、`head_history`、`stream_changes`、`object_grants`、`publish_tasks` | 本人的条目、受众、Head 历史、变化序列、读取授权、发布任务 | 持久 |
| `outbox`、`inbox_receipts` | 投递任务与结果；已接收 ObjId 与准入（幂等） | 持久 |
| `sources`、`followers` | 来源与采集进度、收到的关注 | 持久 |
| `candidates`、`admission_history`、`reading`、`view_cursors` | 候选（Inbox）、首次入列与补看阅读、各待读列表（`feed`、`th-…`）、视图游标 | 应用状态；候选按保留期清理，列表里的保留 |
| `scan_verdicts`、`relations`、`events` | 扫描结论、对象间关系与事件成员、事件 | 持久 |
| `personal`、`capture_shares` | 点赞 / 转发 / 收藏 / 稍后再看 / 点踩及其入口、抓取分享关系 | 持久 |
| `comment_sources`、`author_list`、`tracked`、`participants`、`view_snapshots` | 评论来源、作者列表、追踪的讨论、参与者、视图快照 | 持久 |
| `eval_records`、`eval_tasks`、`tag_overrides`、`eval_changes` | 评价记录、任务、修正、变化流 | 持久 |
| `behavior_events` | 临时行为事件 | 可丢弃，默认 7 天 |
| `agreements`、`consumption_proofs`、`collector_index` | 消费约定与已发证明、收录索引 | 持久 |
| `settings` | 用户设置（默认受众、不看与过滤规则、Topic、收录者、门户资料、许可同意、AI Thread、筛选规则等）、Thread 的负例 `negatives:<thread id>`、各用户的同步游标、草稿 `draft:<id>`、提及记录 `mention:<条目>`、不再提供的版本 `hidden:<ObjId>` | 持久 |
| `zone_feed`、`zone_changes` | Zone 汇总列表与变化序列（Zone 的行，无 `owner`） | 持久 |

## 7. 运行

### 7.1 服务模式

- 构建与安装：`bucky_project.yaml` 模块 `homestation` → `bin/homestation/`；`rootfs/bin/homestation/kernel_pkg.toml`；scheduler `add_homestation()` 写入 `services/homestation/spec|settings`，spec 带 `rdb_instances.homestation-main`、`buckets`（`buckyos_api::homestation_bucket_decls()`）与 `storage_quota_mib`。
- 网关：`boot_gateway.yaml` 把 `/home/*` 转发到 `homestation`，`/kapi/homestation` 走通用路由；鉴权都在服务内完成。scheduler 生成的 `node_gateway_info` 把 `homestation` 主机（`homestation.<zone>`）与 `_`、`www`、`sys` 一样交给 control-panel（Desktop），并列为应用不能占用的保留主机名。
- 用户：system config `users/*`（`profile`、`settings`），缓存 60 秒；服务启动时打开全部用户的 Station，新用户在首次请求时打开。
- RBAC：`g, system:homestation, frame`（含读取 `users/*`），另加 `p, system:homestation, obj://msg-center/owners/*,read,allow`，用于读取每个用户的 Message Center 联系人。
- 设置 `services/homestation/settings`：

```json
{ "collector": false, "disclose_admission": true, "peers": { "<zone>": "<https origin>" }, "evaluation_model": null, "spider": true, "reading_window": 300,
  "default_feed": null, "zone_feed_writers": null, "zone_name": null }
```

- `collector` 让 Zone owner 的 HomeStation 担任收录者；`default_feed` 为用户名或 `~zone`；`zone_feed_writers` 见 §5.7；`zone_name` 是汇总列表的显示名；未设置时取 Zone 展示设置（`system/zone_presentation` 的 `display_name`，其次 ZoneDocument 约定字段），再次为 Zone 主机名。服务每 60 秒重读 Zone 展示设置，`~zone` 资料的 `avatar` 即 Zone 图标。
- 系统依赖：verify-hub 会话令牌、system-config（用户表、用户 DID、Zone 文档、rdb 实例配置）、Message Center 联系人、Zone 命名对象存储与 nfs-server 的 `bucket.*`（kRPC `/kapi/nfs-server`，以服务会话调用）、名字服务（跨 Zone 的 DID 与密钥）、AICC（仅模型评价）。

### 7.2 单机模式与开发网络

```bash
cd src
cargo run -p homestation -- --keygen                # 生成密钥：private_key_pem / public_key_x / did_dev
cargo run -p homestation -- --bucket-specs > hs-buckets.json
cargo run -p nfs_server -- --listen 127.0.0.1:3260 --data-dir /tmp/hs-a-nfs --export tmp=/tmp/hs-a-nfs-export \
  --named-store /tmp/hs-a-nfs/store --bucket-specs hs-buckets.json    # 该 Zone 的 named store 与桶（无鉴权，仅本机）
cargo run -p homestation -- --data-dir /tmp/hs-a --config hs-a.json   # hs-a.json 带 "nfs_server": "http://127.0.0.1:3260"
cargo run -p homestation --example devnet -- --port 4131 --data-dir /tmp/hs-devnet --fresh
```

单机配置字段：`owner`、`owner_name`、`user`（owner 的用户名，默认 `owner`）、`zone`、`nfs_server`（该 Zone 的 nfs-server 地址，必填）、`zone_name`、`users[{user, did, name, contacts, settings, collector, zone_feed_writer}]`（同 Zone 的其他用户）、`default_feed`、`zone_feed_writers`、`private_key_pem` 或 `private_key_file`、`kid`、`listen`、`collector`、`spider`、`workers`、`disclose_admission`、`intervals_s{pull,delivery,select,comments}`、`reading_window`、`tokens{<token>: {principal, did, app_id}}`、`directory{identities{<did>: {zone, user, public_key_x, devices, owner}}, zones{<zone>: <origin>}}`、`contacts[{did, name, friend, blocked, tags, following, avatar}]`、`settings`（初始用户设置）。

配置中的密钥是 Zone 的签名者，配置里的每个用户自动登记为由它签名；本 Zone 的源站默认指向 `listen`。`devnet` 在一个进程里启动 `me` 的 Zone（Desktop 的用户 `me`，令牌 `tok-me`；同 Zone 的第二个用户 `kai`，令牌 `tok-kai`；`me` 的 m1 与 kai 的 k1 列入汇总列表）、alice、bob、sarah 的 Zone、收录者 index 和一个 RSS 夹具站点，预置好友、关注、各类发表、评论、点赞、引用转发与订阅，节点之间只通过协议路径通信；每个 Zone 在进程内带一个 nfs-server（named store 与桶，`tests/common/nfs.rs`）。Desktop 用 `HS_BACKEND=http://127.0.0.1:4131` 接入（见前端 README / UI_DATAMODEL）。

## 8. 验证

```bash
cd src
cargo test -p homestation                    # 单元 + 多节点场景
cargo test -p buckyos-api homestation_reads  # RBAC
cargo test -p scheduler                      # 服务注册
```

真实 Zone（DV，见 `test/test_homestation/test_homestation_dv.ts` 与 Desktop `tests/dv/homestation.spec.ts`）：

```bash
cd test/test_homestation && deno run --config ../deno.json --allow-net --allow-env --unsafely-ignore-certificate-errors test_homestation_dv.ts
cd src/frame/desktop && BUCKYOS_UI_DV_BASE_URL=https://test.buckyos.io npx playwright test --config=playwright.dv.config.ts tests/dv/homestation.spec.ts
```

DV 部署：`uv run buckyos-build.py -s homestation`（以及改了 Zone 主机路由时的 `-s scheduler`、改了前端时的 `-s desktop`），把 `rootfs/bin/homestation/homestation`、`rootfs/bin/scheduler/scheduler`、`rootfs/bin/control-panel/web/` 复制到 `/opt/buckyos/bin/` 的对应位置（先备份），结束进程后由 node_daemon 拉起。

Desktop 前端：`pnpm exec playwright test tests/e2e/pages/homestation.spec.ts`（Mock，18 例，含门户与汇总列表）；`tests/e2e/pages/homestation.threads.spec.ts`（Mock：AI Thread 的向导、Thread 页、持续跟进的设置 / 显示 / 停止与没有 Agent 时的说明，含手机宽度；启动参数打开来源页与带“持续跟进”的向导）；`HS_DEVNET_BIN=<cargo target>/debug/examples/devnet pnpm exec playwright test --config=playwright.homestation.config.ts`（真实后端 devnet，12 例：门户匿名与同 Zone 好友读取、条目链接、汇总列表与“同时发布到 Zone 主页”、`www.localhost` 模拟短域名；devnet 数据在系统临时目录 `homestation-devnet-e2e`，不放 `test-results/`，以免其他 Playwright 运行清目录）。

多节点测试（`tests/`）在同一进程内启动多个真实 Zone 的 HomeStation 服务，各自有 Zone 密钥、数据库、nfs-server（named store 与桶，`tests/common/nfs.rs`）与 HTTP 监听，只通过协议路径交互；一个 Zone 可以有多个用户（`Net::new_zones`），共用该 Zone 的数据库与 nfs-server：

| 文件 | 场景 |
| --- | --- |
| `network.rs` | 按读者身份的展示读取（A66、A69、A32）；投递准入、披露、幂等、Push/Pull 合并（A01、A04、A05）；版本、撤回、旧 Head 重放、先 Head 后对象、同 seq 冲突（A17、A23、A24、A26、A30）；入口命名空间与内容规则（A46–A48）；他人门户的匿名预览、空闲时变化计数不动（A43） |
| `interactions.rs` | 评论与点赞到达作者与收录者、多视图合并与去重、作者移除可观测、取消点赞（A12–A16、A21–A23、A27）；受限内容的转发与评论（A70、A71）；私有 / 公开收藏、普通转发与引用转发（A11、A28、A40、A49、A74） |
| `reading.rs` | 媒体按 ObjId 准备与校验、发布幂等、AI 标签过滤与修正、搜索、不看（A02、A06、A35、A41、A44、A51–A53、A56）；关注补看（A37–A39）；收录者冷启动（A18）；变化读取与压缩重同步（A67、A68） |
| `services.rs` | 评价服务的身份 / 文件 / 路径 / InnerPath 目标、复用与刷新、异步任务、共享（A57–A62）；修正作用域（A64、A65）；消费证明（A19、A20）；权限边界（A25、A43） |
| `sources.rs` | 离线接收方与重试（A13、A33）；Spider、私人抓取、快照与分享（A03、A45、A72），`sources.items` 按 HomeStation 来源列出（快照原位替换卡片）；好友派生关注（A34、A36）；没有 HomeStation 的好友不关注、不投递 |
| `threads.rs` | Agent 代主人调用（别人的 Agent、只读 Agent、白名单外的方法、主人不受影响）；`capture.put` 去重与 `base_on` 更正（列表里原位替换、不重复、关系与事件成员转到新版本）；Thread 的规则不改默认 Feed、删 Thread 不影响 `feed`、负例、`feed` 规则与回填；只进 Thread 的图片（本 Zone 的、好友的、字节已不在的）在列出、读取、打开时的描述与资源状态，未被引用的文件和其他读者仍是 404（#928）；好友没有分享给自己的图片记 `denied`，已删除的记 `unavailable`；规则改 `rev` 后旧结论作废；没有模型时的向导与推荐话题；Agent 代主人 `threads.draft` / `threads.create`（`by: agent`）/ `threads.set_follow`：替换保留 `since`、`patch` 合并、各种形状被拒、停止后 `patch` 回 `notFollowed`、`threads.update` / `delete` / `remove_item` 仍不开放；`inbox.search` 的分词、新的在前、`since`、`limit`、收进列表后不再出现；带 `topic:<id>` 标签的 `capture.put` 被 `tags_any` 规则收进 Thread；`reading.list` 的 `admitted_at` / `opened_at` / `since` 与 `reading.opened`；`sources.items` 按 Spider 来源列出 Inbox 与各列表里的对象（新的在前、翻页、所在列表、来源名、更正只列新版本、别的来源与未知来源、错误码、不给 Agent）；列表里的卡片显示的图片和文章算 held，卡片移除后不算（#933） |
| `object_import.rs` | 上传在 `scratch` 的绑定即持有证明（缺失、绑的是别的对象都拒绝）；发表把版本绑进 `entries`、附件绑进 `published`，编辑后两个版本都在，撤回全部解绑；目录 / ChunkList / 空文件按受众可读；别人的动态预取进 `following-entries` / `following` 并带 `origin`，离开待读且取消稍后再看后解绑 |
| `resource_retry.rs` | 资源取不到的候选（#948）：反复失败、重启后再试都不重写已有绑定，被别处释放的 key 重新绑定；等待期间不重试、不占名额，到时、来源恢复（Pull / Push / 被转发者）或所有者重试后正常入列；来源不断发新内容不拉长等待；等待期间的编辑与撤回 |
| `compose.rs` | 编辑的完整输入与不公开历史、版本列表（读者持有的与作者提供的）；草稿的绑定、定时发布（循环与 `admin.run drafts`）、延后标记、失败通知；@ 提及在受众内投递、不扩大受众、准入陌生人、列表与只通知一次；自己的发表进待读（不计未读、不被过滤、分页）；撤回后删除副本而编辑不删；长文 `cydir` 的正文与插图（本人、读者、门户）；链接预览封面、封面优先级、标签按维度限数、状态、许可同意 |
| `zone.rs` | 一个 Zone 的多个用户：Zone 索引与 DID 查询、同 Zone 互相关注与 Push / Pull、按读者的受众、状态隔离、其他 Zone 关注本 Zone 用户与 Zone 托管签名、伪造主页路径被拒（A75、A76）；汇总列表的写权限、公开限制、展示与变化读取、门户方法匿名可用、汇总列表媒体（A77、A78） |

## 9. 与架构的差异、已知限制与待定

| 项 | 现状 |
| --- | --- |
| Head 字段 | 增加 `publisher`（§2.3） |
| 读者身份 | 跨 Zone 登录换取的 External 会话（§3.2） |
| 我关注的人 | `homestation.following` 是 `sources` 的投影，My Network 只读显示；别处对该 tag 的改动会在下次对账时按 `sources` 改回。HomeStation 自己写 tag 也会产生联系人变更事件，多触发一轮不写任何东西的好友同步与对账（已知） |
| Zone 托管签名 | 服务模式用 OOD 设备密钥替 Zone 的所有用户签名；验证方接受发表者所在 Zone 的设备（已知风险：Zone 可以替其用户签名）。用户自己的密钥（`security/<user>/key`）未使用 |
| Agent | 已支持为发表者（§1）；Agent 没有自己的 Message Center 联系人，`friends`/`group` 受众对它不可用，只发 `public`；跨 Zone 的 Agent 关注未验证 |
| Zone 汇总列表 | 其他 Zone 不能以来源的方式关注汇总列表（URL 探测跳过 `~zone`）；没有置顶或由管理员移出他人条目 |
| 设备签名的跨 Zone 验证 | 依赖对方解析发表者 / 设备 DID Document（`authentication` 或设备 `owner`）；未在真实多 Zone 环境验证。did:dev 设备 DID 无可解析的 owner 关系 |
| 网关缓存 | 未配置 NamedInboxCacheServer，`cached` 只会来自对端网关 |
| 大文件 | 只预取与校验单 chunk 文件；chunk list 内容记为 `reachable`，不预取、不校验 |
| 媒体令牌 | 浏览器媒体元素用 `/home/<user>/objects/<ObjId>/content?access=<session token>` 取内容（已知风险：令牌在 URL 中）。2026-10-26 评估后保留、不改成 `/bucket/v1` + 单 key 只读令牌：读者授权是条目受众（好友 / 分组 / 指定 DID / 关注者）而不是桶权限，别人动态的内容在 ambient 桶里可能不在本地，要经 HomeStation 按需从持有者再取，`/bucket/v1` 的 v1 只回 404；单 key 令牌要每个媒体一次 RPC 签发且同样放在 URL 里。匿名公开读取 `/home/<user>/...` 是对外协议，不变。后续可让 `/home/` 路径接受同源 SSO cookie，去掉 `access=` |
| 点踩 | 仅本地反馈，不发表、不计数（TODO §13 待确认） |
| 默认受众 | 公开，可在偏好设置修改（TODO §13 待确认） |
| 门户 | Desktop 路由 `/homestation/<user>`、`/homestation/<user>/<key>`、`/homestation/~zone`，短域名 `/` 为默认发表流（§5.7）；门户只读，登录访客可以关注；评论只显示作者视图 |
| 多级回复、按版本撤回、越过包裹层评论 | 未实现（§21 待定） |
| 模型评价 | 已接 AICC，但没有自动化测试；默认关闭 |
| AI Thread | Thread 列表不预先准备资源（§5.2）：好友的图片第一次显示前没有宽高，`resources` 到打开时才准确；回填只看 Inbox 最新 2000 条和各列表；推荐向导的模型调用没有自动化测试，只测了没有模型的退路；扫描要主人有 Agent，没有时只按关键词 |
| 收录者 | 只提供评论视图与最近公开发表；没有检索接口与运营策略 |
| 内联上限、受众枚举、游标与分页编码、压缩策略 | 按本文的实现选择，宣布稳定前可调整 |
| DV | 2026-10-09 在 test.buckyos.io 验证通过（v0.2 多用户版）：服务为 Zone 的 3 个用户（devtest、alice、bob）各开一个 HomeStation；alice、bob 的好友派生关注经本机监听投递到 devtest 并被接受，devtest 经同一路径 Pull alice、bob 无错误；Zone 索引与 DID 查询、`/home/<user>/*`、Zone 汇总列表、匿名 `portal.*`、发表 / 编辑 / 点赞 / 评论 / 撤回、NDM 上传与读取、评价服务；Desktop 发布并同步到 Zone 主页，匿名访问 `/homestation/~zone`、`/homestation/devtest`、条目链接，`www.test.buckyos.io/` 与 `homestation.test.buckyos.io/` 打开默认发表流（scheduler 已生成 `homestation` 主机路由）。未验证：跨 Zone（对方验证 Zone 托管签名、向其他 Zone 投递与 Pull），DV 环境里没有可达的第二个 Zone |


### 标准文件与目录导入

浏览器先调 `object.upload_target {name}` 取得本人 `scratch` 桶里的一个新 key，再用 WebSDK `importFiles` / `ensureUploaded({ bind })` 上传，finalize 时 `auto_bind` 到该 key（7 天内有效，不再“只 put 不 pin”），然后 `object.register {objId, key}`：媒体附件的类型由对象自身的 `mime` 判定，`/content` 的 Content-Type 也读它。服务读这个绑定，确认它绑的正是该 ObjId（用户自己的上传就是持有证明），全依赖完整后登记对象树。不带 `key` 的登记（Agent 的产物）仍把调用者会话原样转发到 NDM `get_object` 检查读取权（不借用 HomeStation 服务身份）。`object.register` 只接受本用户的非 restricted session。图片、音视频保留专用类型，普通文件/目录用 `file` / `dir` 附件及 `content.type=files`。媒体展示元数据独立于 canonical 对象，发布时核对类型和非空；目录不自动转 ZIP 或图片集。

FileObject 内容通过 NamedStore `open_reader` 支持 ChunkList，内容响应流式输出并支持 Range，不限文件大小；目录 JSON 可逐层读取，子对象与 chunks 继承同一条目的受众授权，撤回后停止访客访问。发表时在写数据库之前把版本绑进 `entries`、把每个附件按 ObjId 绑进 `published`（`<namespace>/<entry key>/<version>/<n>`）；数据库写失败就解开刚绑的 key；撤回后解绑整个条目，再撤回一次会补做没解开的绑定。普通 Zone 的浏览器授权/断网恢复仍需在部署环境验收；独立服务测试用进程内 nfs-server 预置对象与 scratch 绑定验证业务读写和权限。
