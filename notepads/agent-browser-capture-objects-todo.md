# Agent 浏览器抓取的结构化数据：新标准对象与 FeedObject（TODO）

> 状态：**2026-12-04 已实施，未提交、未推送**（三个仓库）。真实 Zone 的验收（§8 第 11 条）没做，只拿公开网页离线核对了解析。实施记录、和本单不同的地方、缺口见 §12。
>
> 实施前：owner 2026-12-04 在 §10 批注了 Q1–Q16，正文已按批注回写（改动最大的是 Q5：FeedObject 挪进 cyfs-ndn 并冻结，§4；Q11：订单尽量全，§5.3）。回写时新出的 Q17–Q20 owner 也已答复（都按推荐），§4 补了 owner 对 FeedObject 本质的定义。§10 没有待定的问题了，可以实施。现状核对于 2026-12-04：buckyos `bbae20d1e`、cyfs-ndn `9b64939`、buckyos-websdk `80e7333`，下文行号以这些提交为准。
>
> 来源：owner 2026-12-04 的方向（§1.1）；[Agent 浏览器产品调整 TODO](agent-browser-product-upgrade-todo.md) §1.1 的批注“基于用户登录后读取的 email/购买记录/自己的网店 等重要个人信息的整理的产品……需要另起TODO”。
>
> 范围：从抓取的角度，定义能被 FeedObject 包裹的新标准对象（商品、订单、活动与日程、邮件），让 FeedObject 能表达“发生了什么”，以及抓取侧怎么产出它们。用这些数据做成的产品（比价、价格曲线、日程视图、邮件视图、放在哪个 App）不在本单，见 §9。

## 0. 怎么用这份文档

- §1 方向，§2 现状，§3 模型（名词和动词），§4 FeedObject 挪进 cyfs-ndn 并冻结，§5 四种新对象，§6 抓取侧，§7 任务，§8 顺序和验收，§9 不在本单，§10 owner 定的问题，§11 已知风险，§12 实施记录。
- 写成“推荐”的地方是我的建议，各对应 §10 的一个 Q。owner 在 §10 批注，我回写正文。Q1–Q20 都已定，正文里不再写“推荐”。
- 对象的字段是草案，名字和上限都可以改。请先看 §3 的原则：它们定了，字段才好定。

## 1. 方向

### 1.1 owner 原话（2026-12-04，逐字）

> 从 AgentBrowser 抓取信息的角度触发，需要再cyfs-ndn中定义一些新的标准对象，可以被FeedObject包裹。 我的想法如下，你可以根据这个方向展开，基于数据抓取的角度对FeedObject和标准对象的完善写一个TODO。
>
> 1）电商网站看到的 商品信息， 自己的购买记录（注意区分购物车中的和已经购买的），用来方便用户跨站比价和跟踪价格
>
> 2）日程（公共日历，或则打开google calener看到的信息），这个不但要看到新的，还因看到老的跟踪。FeedObject本身应该是一个动词。events 等信息 （https://www.eventbrite.com/），一个活动很多时候可以看作一个文章，但通常更关注事件地点人物等物理信息。
>
> 3）电子邮件

我的读法：“触发”读作“出发”，“再cyfs-ndn中”读作“在 cyfs-ndn 中”，“或则”读作“或者”，“还因看到老的跟踪”读作“看到过的老的也应跟踪”。

### 1.2 owner 批注里的原则（2026-12-04）

批注里有几条不只回答一个问题，管着整单（原话见 §10）：

- **Agent 浏览器是万能的兜底，协议是后续的加速。**（Q12）现在不接协议而用 Agent 浏览器，是要先有一条对任何网站都走得通的路；以后逐个加协议支持（IMAP、日历接口、商家接口），为的是更快、更准、少花 token。IMAP 之于邮件，就像 RSS 之于文章（Q10）。所以每种对象都必须有一条只靠浏览器的路，结构化数据和协议是在它之上省 token 的捷径（§6.1）。
- **FeedObject 和 MsgObject 一样是信封，信封的设计应当能冻结。**（Q5）MsgObject 已经在 cyfs-ndn，FeedObject 也放进去。名词可以一种一种地加，信封不跟着改（§4）。
- **要不要用模型决定跟踪的频率**，因为模型有 token 预算。（Q9，§6.6）
- **订单尽量收全**，以后这里可能是主人写评价的入口；要照顾主人查历史订单的需要，发票这类很重要。（Q11，§5.3）
- **价格变化是“我看到的”价格变化**，由聚合包裹同一件商品的多条 FeedObject 得到，不另设价格对象。（Q2，§3.3）

### 1.3 我的理解

1. **名词是新的标准对象，动词是 FeedObject，两者都在 cyfs-ndn。** 商品、订单、活动、邮件各是一种 CYFS 标准对象，对象里只放这个东西本身的事实，不放谁抓的、什么时候抓的：事实没变，ObjId 就不变。一条 FeedObject 说“这个东西在某处出现了 / 变了 / 没了”，`wraps` 名词这一版的 ObjId；时间、来源、抓取的人都记在 FeedObject 上。
2. **跟踪老的，就是同一个东西的一串动词。** 同一个东西（身份键相同，§3.1）的 FeedObject 用 `base_on` 串成链：价格历史、活动的改期和取消、订单从下单到送达，都在这条链上。东西没变就不产生新的 FeedObject，“最近一次看到还是这样”只是库的索引里的一个时间。
3. **购物车里的和已购买的是两种对象。** 已购买的是订单（商家给了订单号，价格是实付的）；购物车里的是商品，“在购物车里看到”记在 FeedObject 上（`source.section` 是 `cart`）。类型不同，不会混；同一件商品买前的标价和买时的实付也对得上（§5.3）。
4. **活动可以当文章看，但重点是时间、地点、人。** 这三样做成结构化字段；长的介绍按 Spider 文章的做法存成 Markdown 文件，由活动对象引用。
5. **邮件发出后不会变**，只有“收到”和“发出”。已读、星标、标签是主人随手改的状态，不进邮件对象。
6. **字段由用途决定。** 比价要能认出不同网站上的同一件商品（GTIN、品牌加型号、规格），价格要能比较（不用浮点数，带币种）；跟踪要有稳定的身份键，并排除易变的字段；日程要能放进主人的日历（AIWS `buckyos.calendar@1`）。

## 2. 现状

### 2.1 FeedObject（`cyfeed`）

- 定义在 HomeStation，不在 cyfs-ndn：`src/frame/homestation/src/protocol.rs:176`，ObjType 常量在同一文件第 11 行；字段见 [HomeStation 协议与实现](<../design/homestation/HomeStation 协议与实现.md>) §2.2。[HomeStation 架构设计](<../design/homestation/BuckyOS HomeStation 架构设计.md>) §5.1 的标题就是“Envelope 同构化”，§5.3 说它“宜定义为新的 CYFS 标准对象类型”，还没挪。
- 同一种对象现在有三份实现：HomeStation 的 Rust（`protocol.rs`，12 个源文件用到）、Spider 的 TS（`src/tools/buckyos-agent/lib/site/feed.ts` 的 `feedObjectProblems`、`feedObjectId`、`buildFeedObject`）、Desktop 的类型（`src/frame/desktop/src/app/homestation/protocol/feed.ts`）。前两份共用测试向量 `test/opendan/fixtures/site/feed_object_vectors.json`（`src/frame/homestation/tests/site_feed_vectors.rs`、`lib/site/feed_test.ts` 都读它）。已经有走样：Desktop 的 `CommentType` 没有 `dislike`。websdk 里没有 FeedObject。
- MsgObject 在 cyfs-ndn：`src/ndn-lib/src/msgobj.rs`，《标准对象》§16。它的做法是 FeedObject 进 cyfs-ndn 的样板：flatten 的 `meta` 放扩展；不认识的 `rel` 值保留为 Unknown、按普通消息处理；`validate()` 加 `from_json_value_checked()`；改字段是 breaking change，在章节开头写版本说明（“v2（2026-09-30，breaking change）”）。
- `kind` 只有 `post` / `comment`，`comment_type` 是评论和互动。没有表达“变了”“没了”的字段：Spider 文章的更正是一个新对象加 `base_on`（[Spider Library Protocol](<../design/opendan/protocol/Personal Site Protocol.md>)（下称 PSP）§3.4），HomeStation 原生发表的更新走可变入口的 Head（架构 §5.4）。
- `content.type`（`protocol.rs:84`）有 `files text image video audio article link product`。`product` 是卖家自己发的商品卡片（架构 E08：`publication_category: product`，`link` 指向购买页，不包裹任何对象）。
- `wraps` 的校验只要求是 ObjId（`validate_feed_object`，`protocol.rs:628`）；但 HomeStation 准备资源时只会从命名存储取 `cyfile` / `cydir` / ChunkList（`objects.rs:450` `load_local`、`:493` `object_dependencies`，别的类型回 `unsupported attachment object type`）。
- HomeStation 自己的对象不许浮点数，只有 `cyfile` 例外（`protocol.rs:361` `serde_jcs_string`）。
- `source` 是 `{ kind, original_url, original_author?, name?, captured_at_ms }`（`protocol.rs:163`），记不下“在来源的哪一处看到的”（购物车、订单列表、收件箱）。

### 2.2 Spider 库与 Agent 浏览器

- 来源包的 `extract.ts` 只能交回文章（PSP §4.2；`src/tools/buckyos-agent/lib/site/types.ts:265` `RawArticle`、`:291` `Extracted`）。流水线：图片 → Markdown → FeedObject 外壳 → 文章 JSON → `feed/<source>.json` → `capture.put`（PSP §5.1、§5.4）。外壳是私人抓取：主人名义、没有 `entry`、只在本地、不签名。
- 要登录的来源（`needs: login`）用 `ctx.browser` 在后台标签页里带着主人的登录态跑脚本（[Agent Browser Protocol](<../design/opendan/protocol/Agent Browser Protocol.md>)（下称 ABP）§7.1）。现有的样板来源都是新闻（`src/tools/buckyos-agent/site-sources/`）。
- 主人浏览时，服务端只机械地记网址、标题、停留（ABP §7.3）；按「＋」时机械地数页面上的表单和文章标记（ABP §7.2）。页面里的结构化数据（JSON-LD）没有人读。
- Spider 桶是 data 类，只收 `cyfile` / `cydir`，HTTP PUT 只写 FileObject（cyfs-ndn `doc/bucket_store.md` §2.2、§10.1）。别的具名对象要进 object 类的桶，或经 NDM `put_object` 登记（只有临时的 hold）。

### 2.3 cyfs-ndn 的标准对象

- 已有 `cyfile cydir cypath cyinc cyrel cyact cymsg cyrece pkg cymap clist`（cyfs-ndn `doc/CYFS Protocol/CYFS 标准对象.md` §2，下称《标准对象》）。没有商品、订单、活动、邮件。
- `BaseContentObject`（《标准对象》§9）带 `create_time` / `last_update_time`、`owner` / `author`。架构 §5.3 已说明不可变对象不宜整体沿用它，理由对新对象同样成立。
- `cyact` ActionObject（§14）有 `purchased`、`viewed` 等动作，但 `subject` 是 ObjId 不是 DID，也记不下来源；它现在只给 Repo 的安装证明用。不拿它当本单的动词。
- `cymsg` 是 DID 之间的消息（`from: DID`），装不下电子邮件的地址、Message-ID 和线程头。
- `cyrel` 的 `same` 能表达“两个对象是同一个东西”，跨站比价的匹配以后要共享时可以用。
- `KnownStandardObject`（§19）只认 `cydir cyfile clist cymsg`：只有它们的子对象会在 pin、NDM 登记时级联保留。
- TS 镜像在 websdk `src/ndn_types.ts`，经 `ndn` 命名空间导出；Rust 是参考实现，输出 SDK 用的测试向量（[WebSDK 标准对象 TODO](websdk-standard-objects-todo.md) §2）。
- `cyfile` 的常用 meta 里有 `geo { lat, lon, … }`（§10.1），浮点数保留 6 位小数，Rust 和 TS 算出同样的 ObjId。

### 2.4 别处已有、要对齐的

- AIWS 的标准日历表 `buckyos.calendar@1`（`src/frame/aiworkspace/schemas/standard-tables.md`）：`title`、`all_day`、`start` / `end`、`start_date` / `end_date`（全天活动的结束日**包含在内**）、`status`（`confirmed` / `tentative` / `cancelled`），`ext` 里有 `rrule`（RFC 5545 的子集）、`exdate`、`recurrence_id`、`tz`（IANA）、`location`、`rule_text` 等。活动对象要能机械地换成这张表的一条。
- 画报单把“工作画报（要读邮件、日程）”留到了以后（[AI Topic 画报 TODO](ai-topic-goal-pictorial-todo.md) §9）：它会是邮件和日程对象的第一个消费方。
- 全仓没有 iCalendar VEVENT 和 MIME 邮件的解析（AIWS 只有 RRULE 子集的校验和展开）。

## 3. 模型

### 3.1 名词对象的共同规则

| 规则 | 做法 | 为什么 |
| --- | --- | --- |
| 只放事实 | 只放来源公布的、关于这个东西的事实；不放抓取者、抓取时间、在哪一处看到 | 两个人抓到同样的内容得同一个 ObjId；没变就没有新版本 |
| 易变的计数不进 | 浏览数、销量、评论数、“N 人感兴趣”、精确的剩余库存和票数、商品页上的预计送达日期都不进（订单的包裹例外，§5.3） | 否则每抓一次都是新版本，跟踪就失去意义 |
| 主人的状态分两类 | 属于“这个东西在来源里的样子”的进：订单状态、日程邀请里主人的答复。东西没变、只是主人随手改的不进：邮件的已读、星标、标签、文件夹 | 前者的变化正是要跟踪的；后者会把不变的邮件变成很多版本 |
| 身份键 | 每种对象按 §5 写明的规则从字段算出身份键，不另设 `uid` 字段 | 用它把同一个东西的各版本串起来；从字段算，不会和字段不一致 |
| 内容引用只用 ObjId | 图片、附件、长正文都是 `cyfile`；网址只作为数据（`url`） | 同架构 §5.5 |
| 不用 `BaseContentObject` | 各类型直接定义自己的字段 | 同 §2.3 |
| 时间 | 时刻用 Unix 毫秒整数（`*_ms`）；日期用 `YYYY-MM-DD`；活动的当地时间用固定写法加 IANA 时区（§5.4）。不用带偏移的时间字符串 | 同一时刻的不同写法会得到不同 ObjId |
| 钱 | `{ "amount": 整数, "currency": "ISO 4217" }`，`amount` 以这个币种的最小单位计（美元按分，日元按元） | 不用浮点数，各语言的 JCS 写法一致 |
| 文本 | 存原文，不翻译；去掉控制字符和两端空白；每个字段有长度上限，超了截短 | 翻译只是展示，放在 FeedObject 的 `content` 里（§3.2） |
| 空值省略 | 空字符串、空数组、空对象、`null` 都不写；接收方用 `from_json_value_checked` 拒绝非 canonical 的写法 | 同 MsgObject（《标准对象》§16），一种语义只有一种写法 |
| 扩展 | 标准里没有的、来源特有的字段放 flatten 的 `meta`，键不能和标准字段重名 | 同 FileObject、MsgObject |
| 大小 | 对象 ≤ 64 KiB；内联文字超过各自的上限时存成 `cyfile` 再引用 | 跨 Zone dispatch 的默认上限 |

### 3.2 FeedObject 是动词

一条抓取得来的 FeedObject 回答：谁（`publisher`，主人），什么时候（`iat`、`source.captured_at_ms`），在哪里看到（`source`，新加 `section`），发生了什么（新加 `act`），关于哪个东西的哪一版（`wraps`），之前是什么样（`base_on`，同一条链的上一条 FeedObject）。

`act` 只有三个值，都靠机械比较得出，不靠模型判断：

| `act` | 条件 | `wraps` | `base_on` |
| --- | --- | --- | --- |
| `added` | 这条链第一次出现这个身份键，或者 `removed` 之后又出现 | 当前版本 | 第一次没有；再出现时指上一条 |
| `changed` | 身份键相同，名词的 ObjId 和上一次不同 | 新版本 | 上一条 |
| `removed` | 这一处这次是完整列出的（§6.3）而没有它；或者来源明说没有了（404、已下架） | 最后看到的版本 | 上一条 |

领域里的动词由 `act` 和 `section` 合起来表达，不另起一套：

| `section` | `added` | `changed` | `removed` |
| --- | --- | --- | --- |
| `page`（单个商品页、活动页） | 第一次看到 | 价格、库存、时间地点等变了 | 页面没了、下架了 |
| `search`（搜索结果） | 第一次在结果里出现 | 同上 | 不判断：搜索结果不完整 |
| `cart`（购物车） | 加进了购物车 | 车里的商品变了（多半是价格） | 从购物车拿掉了（可能是买了） |
| `wishlist`（心愿单、收藏夹） | 加进去了 | 同上 | 拿掉了 |
| `orders`（订单列表） | 买了 | 订单状态变了（发货、送达、退货） | 不判断：翻页、归档都会让订单“消失” |
| `calendar`（主人的日历） | 新日程、新邀请 | 时间、地点、人、状态（含取消）变了 | 列出的时间窗里被删了 |
| `listing`（来源的列表页：文章列表、主办方的活动列表） | 新文章、新活动 | 文章更正了（PSP §3.4 的 `base_on`）、活动变了 | 活动从列表里没了（不当作取消：取消看 `status`）；文章不判断，旧文章本来就会滚出列表 |
| `inbox` / `sent`（邮件） | 收到 / 发出 | 同一封信的对象变了（邮件本身不变，多半是来源包改了读法） | 不判断 |

- `content` 描述发生的事，不描述东西本身：`title` 是东西的名字，`summary` 由模板按 `act` 和差异生成（“$159 → $129”“改到 12 月 12 日 18:30”“已发货 · UPS”），`cover` 是名词的第一张图。不调模型；库的语言和原文不同时，名字可以按 PSP §5.2 的翻译步骤译。
- 东西没变就不产生 FeedObject；最近一次看到的时间记在库的索引里（§6.5）。
- Spider 的文章也带 `act`（Q4）：第一次抓到是 `added`，更正是 `changed`，`section` 是 `listing`。
- 没有 `source` 的原生发表（HomeStation 的动态、评论）不受影响，不带 `act`。

### 3.3 走一遍：一件外套的价格

| 时刻 | 看到的 | 名词（`cyprod` / `cyorder`） | 动词（`cyfeed`） |
| --- | --- | --- | --- |
| 12-01 | 主人打开商品页，$159 | P1 | F1：`added`，`page`，wraps P1 |
| 12-02 | 又打开一次，还是 $159 | P1（同一个 ObjId） | 不产生；索引里“最后看到”改成 12-02 |
| 12-03 | 加进购物车，$159 | P1 | F2：`added`，`cart`，wraps P1（身份键相同、`section` 不同，是另一条链） |
| 12-05 | 每天的跟踪重取，$129 | P2 | F3：`changed`，`cart`，wraps P2，`base_on` F2，摘要“$159 → $129” |
| 12-06 | 下了单，购物车空了，订单列表多了一单 | O1（这件 $129） | F4：`removed`，`cart`，wraps P2，`base_on` F3；F5：`added`，`orders`，wraps O1 |
| 12-09 | 订单显示已送达 | O2 | F6：`changed`，`orders`，wraps O2，`base_on` F5 |

“我看到的价格变化”就是把包裹同一身份键的 `cyprod` 的 FeedObject 聚合起来，按 `source.captured_at_ms` 排开（Q2）：上表里的 F1、F2、F3、F4 不在同一条链上，但都包着这件外套，合起来就是 $159、$159、$129。不另设价格对象；Spider 库的记录文件（§6.5）是这份聚合的缓存。比价时按 GTIN 或品牌加型号把不同网站的 `cyprod` 归到一起，各取最新的价格；“买时实付 $129，现在 $99”由订单明细和同一身份键的商品对出来。

## 4. FeedObject 挪进 cyfs-ndn 并冻结（Q5）

owner：FeedObject 和 MsgObject 一样是信封，MsgObject 已经在 cyfs-ndn，FeedObject 也应该放进去；信封的设计应当能冻结（Q5）。按最近的演进，FeedObject 作为信封更好冻结（Q17）。

**FeedObject 是什么**（owner，Q19）：它本身承载的只是一个宣告，“观察到 xxx 的 xxx 事情发生”。字段都是这个宣告的组成部分：

| 宣告里的 | 字段 |
| --- | --- |
| 谁宣告（谁观察到的） | `publisher`；签名时 JWT 的 `kid` |
| 什么时候 | `iat`（宣告的时间）、`source.captured_at_ms`（看到的时间） |
| 在哪里看到 | `source`（含 `section`）、`link` |
| 关于哪个东西 | `wraps`（名词的这一版）、`references`（评论、引用的目标）、`base_on`（关于同一件事的上一条宣告） |
| 发生了什么 | `kind`、`comment_type`、`act` |
| 给人看的说明和归类 | `content`、`tags`、`mentions`、`publication_category` |
| 以后去哪里查这条宣告的现状 | `entry` |

由此得出一条规则，管以后所有改动：东西本身的事实进名词，信封只说谁、在何时何处、看到了关于什么的什么事。要往信封上加东西，先问它是不是这个宣告的一部分；不是就进名词，或者另立一种名词。

### 4.1 落点

- **cyfs-ndn**：`src/ndn-lib/src/feedobj.rs`，`lib.rs` 加 `OBJ_TYPE_FEED = "cyfeed"`；《标准对象》在 MsgObject 之后加一章“FeedObject（ObjType: `cyfeed`）”。`KnownStandardObject` 认 `cyfeed`，子对象是 `wraps`、`content.cover`、`content.media[].object`。`base_on` 和 `references` 指向的是别的发表，不是这一条的内容，不算子对象（同 MsgObject 的 `reply_to`、`relates_to`，《标准对象》§19）。这样 pin 一条 FeedObject 就连同它包的名词、名词的图片和正文一起保留。
- **websdk**：`ndn_types.ts` 加 FeedObject 的类型、`validateFeedObject`、ObjId 计算。Spider 的 `lib/site/feed.ts` 和 Desktop 的 `protocol/feed.ts` 改用它，删掉自己的那一份（§2.1 的三份实现合成一份）。
- **HomeStation**：`protocol.rs` 删掉 `FeedObject` 和它的各个子结构、枚举，改用 `ndn_lib` 的；`validate_feed_object` 只剩要 HomeStation 上下文才能查的部分（§4.5）。
- 只挪 `cyfeed`。Head（`cyfhead`）、关注声明（`cyfollow`）、共享评价（`cyfeval`）、消费证明（`cyfproof`）是 HomeStation 协议自己的对象，不是信封，留在 HomeStation（Q17）。

### 4.2 冻结是什么意思

- 《标准对象》的这一章标明“v1，冻结”：字段的集合、每个字段的含义和写法不再改。
- 以后要表达新东西，不改信封，走两条路：加一种名词对象（航班、快递单……，§9），或者用 flatten 的 `meta`（Q19）。
- **值域分封闭和开放两种**（Q18）：
  - 封闭：`kind`、`comment_type`、`act`。校验规则依赖它们的值，不认识的值拒绝。
  - 开放：`content.type`、`source.kind`、`source.section`、`references[].relation`、`publication_category`。它们是标签：不认识的值原样保留、照常收下，显示时用 `content` 的标题、摘要、封面；认识的值才有对应的校验（§4.4）。加一种名词，只是给这几个值域多一个值，老的接收方照样收、照样显示。同 MsgObject 不认识的 `rel` 保留为 Unknown。
- **不认识的顶层字段进 `meta`、原样保留**（Q19）：老的接收方收下带新字段的对象，再序列化出来 ObjId 不变，转发出去仍是同一个对象。`meta` 是给将来留的保险，不当作常用的扩展口：信封不应该经常改（owner，Q19）。来源特有的东西放在名词自己的 `meta` 里，不放在信封上。
- 真要改字段就是 breaking change：要 owner 同意，章节开头写版本说明，做法同 MsgObject v2。对象里不加版本号。
- 冻结以后再改就要走 breaking change，所以挪进去之前把字段逐个过一遍（§4.3）。

### 4.3 字段（冻结的 v1）

| 字段 | 规则 | 相对现在 |
| --- | --- | --- |
| `kind` | `post` / `comment`，封闭 | 不变 |
| `comment_type` | `text` / `like` / `dislike` / `bookmark` / `repost` / `quote`，封闭；`post` 没有，`comment` 必须有 | 不变；Desktop 的类型少了 `dislike`，改用 websdk 的类型后自然补上 |
| `publisher` | DID | 不变 |
| `iat` | Unix 秒 | 不变：它是 JWT 的注册声明名，RFC 7519 规定是秒。对象里别的时刻都用 `*_ms` |
| `nonce` | string | 不变 |
| `entry` | 可变入口：DID，或 `https://` / `cyfs://` 网址 | cyfs-ndn 只查这个语法；`https://<zone>/home/<user>/<namespace>/@/<key>` 的路径布局和命名空间由 HomeStation 查（§4.5）。HomeStation 可以托管在别处（架构 §4.4），信封不绑死它的路径 |
| `content` | `{ type, text?, title?, summary?, cover?, media?, user_status? }`；内联文字合计 ≤ 8000 字，`media` ≤ 9 | `type` 改成开放值域，已知值加 `event`、`email`、`order`；`product` 两用：不包裹对象的是 E08 的卖家卡片，`wraps` 一个 `cyprod` 的是抓到的商品 |
| `wraps` | ObjId | 不变；可以是 `cyprod` / `cyorder` / `cyevent` / `cymail` |
| `references` | `[{ relation, object_id }]`，`relation` 开放 | 不变 |
| `tags` | 话题 ≤ 16、`person:` ≤ 16、`place:` ≤ 4，每个 ≤ 64 字 | 不变 |
| `source` | `{ kind, original_url, original_author?, name?, captured_at_ms, section? }` | 加 `section`；`kind`、`section` 开放，已知的 `section` 见 §3.2 |
| `act` | `added` / `changed` / `removed`，封闭 | 新加（§3.2） |
| `link` | http(s) 网址：这个东西自己的网址（商品页、活动页、订单详情页、网页邮箱里这封信的地址） | 不变 |
| `publication_category` | 开放，已知 `work` / `product` | 不变 |
| `base_on` | ObjId | 不变 |
| `mentions` | `{ dids }`，互不相同的 DID，≤ 20 | 不变 |
| `meta` | flatten 的扩展，键不能和上面的字段重名 | 新加（Q19） |

整个对象 ≤ 64 KiB，不许浮点数（`meta` 里也不许）。上限常量随对象一起挪进 cyfs-ndn。

### 4.4 校验（cyfs-ndn `FeedObject::validate()`）

- 现有的结构校验（[HomeStation 协议与实现](<../design/homestation/HomeStation 协议与实现.md>) §2.2，A48）全部挪过去：`kind` 和 `comment_type` 的搭配、ObjId 字段不许是网址、标签和 `mentions` 的上限、`user_status`、各类评论的 `comment_on` / `wraps` / 正文要求。
- 有 `act` 就必须有 `source` 和 `wraps`；`changed`、`removed` 必须有 `base_on`。`source.section` 只能和 `act` 一起出现。
- `content.type` 是已知值时，`wraps` 的 ObjType 要对应：`product` ↔ `cyprod`（或不包裹，即卖家卡片）、`order` ↔ `cyorder`、`event` ↔ `cyevent`、`email` ↔ `cymail`、`article` ↔ `cyfile` / `cydir`。不认识的 `content.type` 不查。
- `FeedObject::from_json_value_checked(value)`：同 MsgObject，拒绝非 canonical 的写法（`null`、空数组、空对象），返回按收到的 JSON 算出的 ObjId。
- 带凭据的地址不能进对象，比如 Google 日历的私密 iCal 地址（§6.1）。这条机器查不出来，写进来源包的规则（M1）。

### 4.5 HomeStation 还要改的

- 收到 FeedObject 先调 `validate()`，再查只有它能查的：`entry` 的路径布局和命名空间（`EntryRef`）、命名空间归属（要查目录）、自己的收取策略。
- §7 的 H 组：收下随附的名词对象并校验，准备资源时认这四种类型和它们的子对象，搜索文字带上名词的主要字段。按 `base_on` 把 Inbox 里的旧版本换成新版本（`capture.put` 回 `replaced`，PSP §5.4）对记录照样适用：Inbox 里一条链只显示最新的一条。

## 5. 新标准对象

ObjType 的名字是 `cyprod`、`cyorder`、`cyevent`、`cymail`（Q15）。

### 5.1 共用的结构

| 结构 | 形状 | 规则 |
| --- | --- | --- |
| Money | `{ "amount": 12900, "currency": "USD" }` | `amount` 是非负整数，按 ISO 4217 的小数位换成最小单位（折扣也写正数，方向由字段名表示）；币种是三个大写字母。小数位表在 SDK 里解析价格文字时用，Rust 只校验形状 |
| Party（人或组织） | `{ "name"?, "email"?, "url"?, "did"?, "role"? }` | 至少有 `name`、`email`、`url` 之一；`email` 一律小写；`did` 只在来源自己写明时才填，不从邮箱推断；`role` 的取值见各类型 |
| Place | `{ "name"?, "address"?, "locality"?, "region"?, "country"?, "postal_code"?, "geo"? }` | 至少有 `name` 或 `address`；`address` 是一行文字；`country` 是 ISO 3166-1 的两个大写字母；`geo` 和 `cyfile` 的 `geo` 同形同规则（Q13），不做逆地理编码 |
| Recipient（收件人、账单人） | `{ "name"?, "phone"?, "place": Place }` | 订单用（§5.3）；`phone` 按页面上的写法，只去掉空白；`place` 不带 `geo`（订单页不给，也省得 HomeStation 为 `cyorder` 放开浮点数） |
| 图片 | `"images": ["cyfile:…"]` | 至多 9 张，按来源的顺序（同 FeedObject 的 `media` 上限） |
| 长正文 | `"body": "cyfile:…"` | `text/markdown` 的 FileObject，图片写成 `![alt](<图片的 cyfile ID>)`，写法同 PSP §3.4 的 Markdown |
| `lang` | BCP 47 | 原文的语言，取不到就省略 |

### 5.2 商品 `cyprod`

一个网站上的一件商品（选了规格时是那个规格）此刻公布的样子，包括价格。价格和描述放在同一个对象里，不拆成商品和报价；价格变化靠聚合包裹它的 FeedObject 看出来（Q2，§3.3）。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `site` | string，必填 | 网站的主机名，小写，去掉开头的 `www.`（`amazon.co.jp`、`shop.example.com`） |
| `site_id` | string ≤ 128 | 网站自己的商品编号（ASIN、SKU、item id）；选了规格时是规格的编号 |
| `url` | string，必填 | 商品页的规范化网址（ABP §5.1） |
| `name` | string，必填，≤ 300 | |
| `brand` | string ≤ 120 | |
| `mpn` | string ≤ 64 | 厂商型号 |
| `gtin` | string | 只留数字；GTIN-8 / 12 / 13 / 14 左补零到 14 位；校验位不对就不写。ISBN-13 也是 GTIN-13 |
| `variant` | object | 选定的规格，原文的键值，如 `{ "Color": "Black", "Size": "M" }`，至多 8 项 |
| `category` | string ≤ 300 | 网站上的分类路径，用 ` > ` 连接 |
| `images` | §5.1 | |
| `offer` | object | 见下 |
| `rating_permille` | 整数 0–1000 | 评分除以满分再乘 1000（4.6 / 5 → 920）。评论数不进（§3.1） |
| `lang` | §5.1 | |

`offer`：

| 字段 | 说明 |
| --- | --- |
| `price` | Money：这个规格一件的售价，主人看到的，不含运费和税。没选规格、看不到单一价格时改写 `low_price`、`high_price` |
| `list_price` | Money：划线价 |
| `availability` | `in_stock` / `out_of_stock` / `preorder` / `backorder` / `limited` / `discontinued`，按 schema.org ItemAvailability 映射（`SoldOut` → `out_of_stock`，“仅剩 3 件” → `limited`）；看不出来就省略 |
| `condition` | `new` / `used` / `refurbished` / `damaged` |
| `seller` | string ≤ 120：平台上的第三方卖家 |
| `shipping` | Money：页面写明的固定运费；随地址变的不写 |

- **身份**：`prod:<site>/<site_id>`；没有 `site_id` 时 `prod:<url>`。
- **子对象**：`images`。
- **不进对象**（§3.1）：评论数、销量（“过去一个月 1000+ 人购买”）、精确库存、预计送达、优惠券、会员价。
- 同一个页面、同一个规格，不同的人看到的价格可能不同（地区、会员、是否登录）。对象记的就是主人看到的；两人看到的不同，就是两个对象。

```json
{ "site": "shop.example.com", "site_id": "48213-BLK-M",
  "url": "https://shop.example.com/products/trail-jacket?variant=48213",
  "name": "Trail Jacket", "brand": "Northpeak", "mpn": "NP-TJ-26", "gtin": "00812345678901",
  "variant": { "Color": "Black", "Size": "M" }, "category": "Outdoor > Jackets",
  "images": ["cyfile:…"], "lang": "en", "rating_permille": 920,
  "offer": { "price": { "amount": 12900, "currency": "USD" },
             "list_price": { "amount": 15900, "currency": "USD" },
             "availability": "in_stock", "condition": "new" } }
```

### 5.3 订单 `cyorder`

主人在一个网站上下的一张订单。只有商家给了订单号的才是订单；购物车、心愿单里的是商品（§1.3 第 3 条）。按 owner 的批注尽量收全（Q11）：主人查历史订单时要看的（买了什么、花了多少、怎么付的、寄到哪里、发票）都在对象里，以后写评价也从这里进。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `site` | string，必填 | 同 `cyprod` |
| `order_id` | string，必填，≤ 128 | 商家的订单号 |
| `url` | string | 订单详情页 |
| `placed_on` | `YYYY-MM-DD`，必填 | 下单日期（订单页通常只给日期） |
| `status` | 必填 | `placed` / `processing` / `shipped` / `delivered` / `cancelled` / `returned` / `refunded`；看不出来时是 `placed`。部分发货、部分退货看各项的 `status` 和 `shipments` |
| `seller` | Party | 卖家；平台上的第三方卖家写在各项上 |
| `buyer` | Party | 下单的账户在页面上显示的名字、邮箱 |
| `items` | 数组，1–100 项 | 见下 |
| `total` | Money | 实付总额 |
| `charges` | 数组，≤ 20 | 费用明细，按页面的顺序：`{ "label": 原文, "kind"?, "amount": Money }`，`kind` 取 `subtotal` / `shipping` / `tax` / `discount` / `fee` / `gift_card` / `other`。网站的费用项各不相同（进口税、服务费、礼品包装），所以留原文，`kind` 方便汇总 |
| `payments` | 数组，≤ 10 | `{ "method": 原文, "last4"?, "amount"?: Money }`：`method` 如 “Visa”“PayPal”“礼品卡”；`last4` 是页面显示的卡号末四位，必须是 4 位数字 |
| `ship_to` | Recipient | 收货人、电话、地址 |
| `bill_to` | Recipient | 账单人和地址（发票上的） |
| `shipments` | 数组，≤ 20 | `{ "carrier"?, "tracking"?, "tracking_url"?, "status"?, "shipped_on"?, "expected_on"?, "delivered_on"?, "items"? }`：`status` 取 `shipped` / `delivered` / `returned`；日期都是 `YYYY-MM-DD`；`items` 是这个包裹里的项在 `items` 里的下标 |
| `refunds` | 数组，≤ 20 | `{ "amount": Money, "on"?: 日期, "reason"?: 原文, "items"?: 下标 }` |
| `documents` | 数组，≤ 20 | 发票、收据这类文件：`{ "kind", "number"?, "issued_on"?, "name"?, "object": cyfile }`，`kind` 取 `invoice` / `receipt` / `credit_note` / `packing_slip` / `return_label` / `other`。取法见 S11 |
| `notes` | string ≤ 1000 | 页面上显示的下单留言、礼品留言 |

`items[]`：`{ "name", "site_id"?, "url"?, "variant"?, "image"?: cyfile, "quantity", "unit_price"?: Money, "total"?: Money, "seller"?: Party, "condition"?, "status"?, "return_by"?: 日期, "review_url"? }`。

- `site_id`、`url` 的取法和 `cyprod` 相同，所以订单里的一项能对上同一身份键的商品。`status` 只在和整单不同时写（部分退货）。`condition` 同 `cyprod`。
- `return_by` 是页面写明的可退货截止日。`review_url` 是网站给这一项写评价的入口：以后的评价入口从这里跳（§9）。
- **身份**：`order:<site>/<order_id>`。
- **子对象**：`items[].image`、`documents[].object`。
- **不进对象**：完整卡号、有效期、安全码、账户密码和验证码（页面本来不显示，出现了也不收）；“再买一次”“你可能还喜欢”这类推荐和广告。
- `shipments[].expected_on` 会变，但一张订单一生只变几次，推迟本身也值得跟踪，所以收。商品页上的“预计送达”仍不收（§5.2）：它随地址、随看的时间每次都变。
- 这些字段多是个人信息：订单不送 HomeStation（Q7），也不能授权给花园（§6.5）；风险见 §11。

### 5.4 活动与日程 `cyevent`

一次活动或一条日程。公开的活动（Eventbrite、Meetup、场馆节目单）和主人日历里的日程是同一种对象。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `uid` | string，必填，≤ 512 | 来源给的身份：iCalendar 的 `UID`；网页上的活动用 `<site>/<活动编号>`，取不到编号时用规范化网址 |
| `recurrence_id` | 同 `start` 的写法 | 重复系列里被单独改过的那一次（iCalendar `RECURRENCE-ID`） |
| `sequence` | 整数 | iCalendar 的 `SEQUENCE`（组织者每改一次加一）。`DTSTAMP`、`LAST-MODIFIED`、`CREATED` 不进：前者每次导出都变 |
| `url` | string | 活动页 |
| `title` | string，必填，≤ 300 | |
| `summary` | string ≤ 1000 | 简短说明；长的介绍放 `body` |
| `body` | `cyfile` | 活动介绍，按文章存（§5.1 的“长正文”） |
| `all_day` | bool | 省略即 false |
| `start` / `end` | `YYYY-MM-DDTHH:MM:SS` | 当地时间，配 `tz`；`all_day` 时不写 |
| `start_date` / `end_date` | `YYYY-MM-DD` | 全天活动；`end_date` 包含在内（同 AIWS；iCalendar 全天的 `DTEND` 不包含，换算时减一天） |
| `tz` | IANA 时区名 | UTC 写 `UTC`；来源没给时区（iCalendar 的浮动时间）就省略 |
| `rrule`、`exdate` | | 写法同 AIWS `buckyos.calendar@1`。超出 AIWS 子集的规则原样留在 `rrule`，换成日历表时按 AIWS 的规定放进 `rule_text` |
| `status` | | `confirmed` / `tentative` / `cancelled` / `postponed`。schema.org 的 `EventRescheduled` 记作 `confirmed`（改期本身由 `changed` 表达）；`EventMovedOnline` 记作 `confirmed` 加 `attendance: online` |
| `attendance` | | `offline` / `online` / `mixed` |
| `place` | Place | |
| `online_url` | string | 线上活动的入口（会议链接） |
| `organizer` | Party | |
| `performers` | Party 数组，≤ 50 | 演讲人、表演者；`role` 写来源的说法 |
| `attendees` | Party 数组，≤ 200 | 只有日历里的日程才有。每项带 `rsvp`：`accepted` / `declined` / `tentative` / `needs_action`；主人自己那一项带 `"self": true` |
| `tickets` | 数组，≤ 10 | `{ "name"?, "price"?, "low_price"?, "high_price"?, "availability"? }`，价格是 Money，`availability` 同 `cyprod`；剩余张数不进 |
| `images` | §5.1 | |
| `categories` | string 数组，≤ 8 | 来源给的分类 |
| `lang` | §5.1 | |

- **身份**：`event:<uid>`；有 `recurrence_id` 时 `event:<uid>#<recurrence_id>`。
- **子对象**：`body`、`images`。
- **时间写法固定到秒**（`2026-12-12T18:30:00`），不带偏移：同一时刻只有一种写法；重复的活动跨过夏令时，仍是当地的同一时刻。排序、提醒时按 `tz` 换算成时刻。
- **换成 AIWS 日历表的一条是机械的**：`title`、`all_day`、时间、`status`（`postponed` 记作 `tentative`）、`ext.tz`、`ext.rrule`、`ext.exdate`、`ext.location`（`place` 的 `name` 和 `address` 拼成一行，线上活动用 `online_url`），`ext.source` 记 `{ "object": <cyevent 的 ObjId>, "uid", "url" }`。要不要放进主人的日历是产品的事（§9）。

公开活动：

```json
{ "uid": "eventbrite.com/1234567890", "url": "https://www.eventbrite.com/e/home-gardening-meetup-tickets-1234567890",
  "title": "Bay Area Home Gardening Meetup", "summary": "…", "body": "cyfile:…",
  "start": "2026-12-12T18:30:00", "end": "2026-12-12T21:00:00", "tz": "America/Los_Angeles",
  "status": "confirmed", "attendance": "offline",
  "place": { "name": "Fremont Community Center", "address": "40204 Paseo Padre Pkwy, Fremont, CA 94538",
             "country": "US", "geo": { "lat": 37.548271, "lon": -121.988572 } },
  "organizer": { "name": "Bay Area Gardeners", "url": "https://www.eventbrite.com/o/…" },
  "performers": [ { "name": "Dana Lee", "role": "speaker" } ],
  "tickets": [ { "name": "General Admission", "price": { "amount": 0, "currency": "USD" }, "availability": "in_stock" } ],
  "images": ["cyfile:…"], "lang": "en" }
```

主人日历里的一条（取自 iCal）：

```json
{ "uid": "7kq3c0example@google.com", "sequence": 2, "title": "Design review",
  "start": "2026-12-08T10:00:00", "end": "2026-12-08T11:00:00", "tz": "America/Los_Angeles",
  "rrule": "FREQ=WEEKLY;BYDAY=TU", "status": "confirmed", "attendance": "online",
  "online_url": "https://meet.google.com/abc-defg-hij",
  "organizer": { "name": "Alice", "email": "alice@example.com" },
  "attendees": [ { "email": "bob@example.com", "rsvp": "accepted" },
                 { "email": "owner@example.com", "rsvp": "needs_action", "self": true } ] }
```

### 5.5 邮件 `cymail`

一封电子邮件（RFC 5322 消息）。邮件发出后不变，一封信通常只有一个版本。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `message_id` | string ≤ 998 | `Message-ID` 头，连尖括号原样保留 |
| `from` | Party，必填 | |
| `sender` | Party | 和 `from` 不同时才写 |
| `reply_to` | Party 数组 | |
| `to`、`cc` | Party 数组，各 ≤ 200 | |
| `bcc` | Party 数组 | 只有主人发出的信才看得到 |
| `subject` | string ≤ 998 | 解码后的主题 |
| `date_ms` | 整数 | `Date` 头换成的 UTC 毫秒；没有或解析不了就省略 |
| `in_reply_to` | string | |
| `references` | string 数组，≤ 20 | 只留最后 20 个 |
| `list_id` | string | `List-Id`（邮件列表、订阅邮件） |
| `text` | string ≤ 8000 | 纯文本正文；更长时截短，全文在 `body` |
| `body` | `cyfile` | 纯文本全文（`text/plain`）；`text` 放得下时不写 |
| `html` | `cyfile` | HTML 正文的原文（`text/html`） |
| `raw` | `cyfile` | 整封信的原文（`message/rfc822`），取得到时写 |
| `attachments` | 数组，≤ 32 | `{ "name"?, "mime"?, "size"?, "object"?: cyfile, "cid"? }`。`cid` 是正文引用的内嵌图片；太大没存的只有名字、类型和大小（Q10） |
| `lang` | §5.1 | |

- **身份**：`mail:<message_id>`；没有 `Message-ID` 时用原文的 ObjId（`mail:<raw 的 ObjId>`）。只从网页读、没有原文时（§6.1 的兜底），网页上看不到 `Message-ID`，身份是 `mail:<from.email>/<date_ms>/<subject 的 SHA-256 前 16 个十六进制字符>`。一个来源固定用一种读法；同一封信先从网页读、后取到原文，会成为两条链，知道而不处理。
- **子对象**：`body`、`html`、`raw`、`attachments[].object`。
- **有原文时，其余字段一律从原文机械解析**，不从网页上读：同一封信不论由谁、在哪里抓，都得到同一个对象。
- **不进对象**：文件夹、标签、已读、星标、重要性、推迟；`Received`、DKIM 等其他头（都在原文里）。
- HTML 里的远程图片不取：取了等于告诉发信人这封信被打开了。

### 5.6 每种对象都要实现的

- **cyfs-ndn（Rust，参考实现）**：结构体和 serde（空值省略），`validate()`，`from_json_value_checked()`（同 MsgObject：拒绝非 canonical 的写法，返回按收到的 JSON 算出的 ObjId），`identity_key()`，子对象列表。`KnownStandardObject` 认这四种，`get_child_objs` 返回上面列出的子对象：named store 级联 pin、NDM 登记时，图片、正文、附件一起保留。
- **测试向量**：Rust 测试输出 `valid[] { name, object, object_id }` 和 `invalid[] { name, object, problem }`，websdk 的测试读同一份。
- **websdk**：`ndn_types.ts` 里的 interface、`validate*`、ObjId 计算、`recordKey()`（身份键），经 `ndn` 命名空间导出；写法按 WebSDK 标准对象 TODO 的决定 1、2（interface 加函数，不用 class）。
- **文档**：《标准对象》加章节，§2 的表、§19 的子项遍历一起改；cyfs-ndn `doc/CYFS Protocol/CYFS协议现有标准对象实例.md` 加实例。

## 6. 抓取侧

### 6.1 渠道：浏览器这条路兜底，结构化数据是捷径

owner 的原则（§1.2）：Agent 浏览器是万能的兜底，协议是后续的加速。所以每种对象都要有一条只靠浏览器、对任何网站都走得通的路：Agent 用浏览器看过这个网站，写出来源包；来源包在后台标签页里按 DOM 规则读；DOM 规则读不稳的页面（类名混淆、版式多变，比如网页日历），由 `extract.ts` 调 `ctx.read` 让模型读（§6.2）。页面里的结构化数据、凭普通网址就能取的文件是这条路上的捷径：机械、准、不花 token，有就先用。要接对方接口、要授权的协议（IMAP、CalDAV、Google 日历的 API、商家的订单接口）本期不接（§9）。

| 对象 | 兜底：浏览器（必须做通） | 捷径：结构化数据（有就先用） |
| --- | --- | --- |
| 商品 | 来源包按 DOM 规则读商品页、购物车、心愿单；读不稳的用 `ctx.read` | 页面的 JSON-LD / microdata（schema.org `Product`、`Offer`、`AggregateOffer`），机械映射。Amazon 这类大站多半没有 JSON-LD，实施时核对 |
| 订单 | 来源包读订单列表、详情页和发票（要登录，`needs: login`）；读不稳的用 `ctx.read` | 订单确认邮件里的 schema.org `Order` 标记（第二步，§9） |
| 主人的日历 | 网页日历，后台标签页按周翻，多半要 `ctx.read` | iCal 私密地址（`text/calendar`）：Agent 在日历设置页上取一次，之后凭这个网址直接读，不开浏览器、不用模型（Q12；公司账号可能被管理员关掉） |
| 公开活动 | 来源包的 DOM 规则；读不稳的用 `ctx.read` | 活动页的 JSON-LD `Event`，或页面给的 `.ics` |
| 邮件 | 读网页邮箱里的这封信（DOM 规则，读不稳的用 `ctx.read`） | 网页邮箱的“显示原始邮件”取原文，机械解析 MIME（Q10） |

- iCal 私密地址不算“接协议”：它是 Agent 在网页上取到的一个文件地址，不用对方的接口和授权。但它可能被关掉、被主人重置，所以网页日历这条兜底照样要做通。
- 能机械做的不交给模型：这是 owner 在认出登录这件事上定的原则（Agent 浏览器产品调整 TODO 的 Q19），结构化数据也省 token。
- 记录记下这一版是怎么取到的（`via`：`jsonld` / `ics` / `mime` / `dom` / `model`，§6.5）；跟踪的频率看来源要不要用模型（§6.6）。
- 访问凭据不进任何对象和记录：私密 iCal 地址只存在来源作业的状态里；`source.original_url` 用这个东西自己的网址，没有时用来源的 `home_url`。

### 6.2 来源包的接口（PSP §4.2）

`Extracted` 加两项，原有的 `list`、`items`（文章）不变：

```ts
interface Extracted {
  list: …; items: RawArticle[]; state?: unknown;
  records?: RawRecord[];        // 这一次看到的结构化的东西
  sections?: SectionSeen[];     // 这一次完整列出的地方，§6.3 据此判断 removed
}
interface RawRecord {
  type: "product" | "order" | "event" | "email";
  section: "page" | "search" | "cart" | "wishlist" | "orders" | "calendar" | "listing" | "inbox" | "sent";
  data: object;                 // 名词对象的 JSON；图片、正文、附件先写成网址或原文，
  images?: string[];            //   由流水线取回、存成 cyfile 后填进 data
  body_blocks?: RawBlock[];     // 活动介绍等长正文，同文章的块
  raw?: string;                 // 邮件原文
  gone?: boolean;               // 来源明说没有了（404、已下架、显示已删除）
  via?: "jsonld" | "ics" | "mime" | "dom" | "model";  // 省略时由流水线按用到的辅助函数填，都没用到是 dom
}
interface SectionSeen { section: string; complete: true; window?: { from: string; to: string } }  // 日历的时间窗，YYYY-MM-DD
```

- 新的辅助函数：`ctx.jsonld(doc)`（取 schema.org 节点并映射成 `data`，S2）、`ctx.ics(text)`（S3）、`ctx.mail(raw)`（S4）、`ctx.read(type, root)`（S12）。`extract.ts` 仍然不自己 import 解析库。
- `ctx.read(type, root)`：把页面的一块（`Element` 或文字）交给模型，按这种名词的 JSON Schema 读成 `data`；一次读一个东西，列表页先由 DOM 规则切成条再逐条读。走翻译的那条模型调用（`lib/site/translate.ts`，PSP §5.2），用库的每日额度（§6.6），用完抛 `budget`。读回来的照样过名词的校验，不合法的记一次 `program` 失败。这是浏览器兜底在每次同步时要用模型的地方；Agent 写来源包时用模型看网站是另一回事，不花每次同步的额度。
- `site capture <网址>` 认出页面的主体是 `Product` 或 `Event` 时，收成一条记录，不收成文章（S10）。

### 6.3 `act` 怎么算

- **链** 是 `(来源, section, 身份键)`。库的索引给每条链记：最后一条 FeedObject 的 ObjId、最后的名词 ObjId、第一次和最后一次看到的时间、是否已 `removed`。
- 每次同步，对 `records` 逐条：算名词的 ObjId 和身份键 → 链不存在或已 `removed` 是 `added`；名词的 ObjId 变了是 `changed`；没变只改“最后看到”。带 `gone` 的是 `removed`。
- **`removed` 只在 `sections` 写明这一处这次完整列出时判断**：这一处的链里这次没出现的，是 `removed`。日历只判断上一版的时间落在 `window` 里的。`search`、`orders`、`inbox`、`sent` 不判断（§3.2）。
- **版本爆炸的保护**（PSP §5.3 加一条核对）：一次同步里一半以上的已有链是 `changed`，而且差异都在同一个字段上（多半是漏排除了一个易变字段）时，这一批不发布，按 `program` 失败，提示去改来源包。

### 6.4 流水线

图片、正文、附件先写进桶，拿到 `cyfile` → 填进 `data` → 校验名词、算 ObjId → 按 §6.3 定 `act` → 组 FeedObject（`content` 按模板生成，名字可译，摘要用库的语言）→ 写记录文件（§6.5）和 `feed/<source>.json` → 送 HomeStation（Q7）。步骤、续跑、预算、清理都沿用 `site sync`（PSP §5.1），只在第 4、5 步分出记录的分支。

### 6.5 存放（Q6）

沿用 Spider 库的桶和流水线，一个东西一个记录文件：`_data/r/<type>/<身份键 SHA-256 的前 16 个十六进制字符>.json`。

```json
{ "schema": "buckyos.site.record/1", "type": "product", "key": "prod:shop.example.com/48213-BLK-M",
  "chains": { "<source>/cart": { "feed_id": "cyfeed:…", "object_id": "cyprod:…", "first_seen_at": 1796000000000,
                                 "last_seen_at": 1796300000000, "removed": false } },
  "object": { "…": "最新的一版" },
  "history": [ { "at": 1796300000000, "source": "…", "section": "cart", "act": "changed", "via": "jsonld",
                 "feed_id": "cyfeed:…", "object_id": "cyprod:…", "object": { "…": "这一版" } } ] }
```

- `history` 至多 200 版，超了去掉最旧的。价格曲线、改期记录直接从这里读。
- 名词对象不单独写成桶里的 key（Spider 桶是 data 类，只收文件，§2.2）。它随附在 `capture.put` 里送给 HomeStation（架构 §5.5 的“随附”），HomeStation 校验 ObjId 后存进自己的对象表；Agent、AIWS 等其他消费方读记录文件。
- 只有登录才看得到的记录（订单、邮件、私人日程）不能授权给花园：`site garden grant` 拒绝产出这几类记录的来源，等它们的产品单另定。

### 6.6 跟踪：哪些要定时重取（Q9）

要不要用模型决定频率（owner 的批注）：不用模型的来源只花访问的代价，可以勤；用模型的每次都花 token，按预算放慢。“用模型”指来源包的 `extract.ts` 调了 `ctx.read`；Agent 写来源包时就知道，装来源的作业时按下表定周期（写进手册，M1）。

| 跟踪什么 | 不用模型 | 用模型 |
| --- | --- | --- |
| 购物车、心愿单（整页） | 每天 | 每 3 天 |
| 主人或 Agent 明说要跟踪价格的商品（商品页；没有所属来源的归到 `_found`，同 `site capture`） | 每天 | 每 3 天 |
| 只是看过的商品 | 不重取，只记看到时的样子 | 同左 |
| 主人的日历（时间窗：前 30 天到后 365 天） | iCal 每 30 分钟；网页日历每 2 小时 | 每 6 小时 |
| 关注的公开活动（活动结束 7 天后停） | 每天 | 每 3 天 |
| 订单（近 90 天里还没到终态 `delivered` / `cancelled` / `returned` / `refunded` 的） | 每天 | 每 3 天 |
| 邮件（只取新的，不回头重取） | 每 15 分钟 | 每小时 |

- **预算**（Q20）：库现有的每天 token 上限（`spider.json` 的 `limits.translate_tokens_per_day`，PSP §2）改名 `model_tokens_per_day`，翻译和 `ctx.read` 共用一个额度。额度用完时 `ctx.read` 抛 `budget`：这一次用模型的记录不发布，结果行的 `kind` 是 `budget`，第二天继续；不用模型的记录不受影响。
- 结果行的 `metrics` 加 `read_tokens`（`ctx.read` 用掉的），Spider 维护 Goal 的检查脚本据此看出哪个来源最费 token、该不该换成结构化的路。

### 6.7 主人浏览时看到的商品和活动（Q8）

对应 owner 说的“电商网站看到的商品信息”。在 Agent 浏览器里加一个机械的记录，条件和开关都同浏览记录（ABP §7.3）：主人看着的页面上有 schema.org `Product` / `Event` 的 JSON-LD 时，服务端把这几个节点（至多 64 KiB）连同网址、时间记下来；Spider 维护 Goal 的一个作业把它们变成 `section: page` 的记录。没有 JSON-LD 的网站不在被动记录之列，靠来源包，或主人按「＋」交给 Agent。

## 7. 任务

### 7.1 cyfs-ndn（N）

- **N0** FeedObject（§4）：`src/ndn-lib/src/feedobj.rs`，`lib.rs` 加 `OBJ_TYPE_FEED`。结构体按 §4.3（含 `act`、`source.section`、flatten 的 `meta`）；开放值域写成“已知值加 `Unknown(String)`”，原样序列化回去（同 `MsgRelType`）；`validate()` 按 §4.4，`from_json_value_checked()`；`KnownStandardObject` 加 `Feed`，`get_child_objs` 返回 §4.1 的子对象。JWT 形式同《标准对象》§5.2；要不要像 MsgObject 那样带 `to_jwt`、`verify_*`，按 HomeStation 现在怎么签名、验签来定。
- **N0 的向量**：把 `test/opendan/fixtures/site/feed_object_vectors.json` 现有的用例搬过来，加上：`act` 各值；`changed` 缺 `base_on`、`section` 没有 `act`、`wraps` 和已知的 `content.type` 不对应（都拒绝）；不认识的 `content.type`、`section`，多出来的顶层字段（都收下，再序列化 ObjId 不变）；浮点数（拒绝）。输出到 websdk 的 `tests/feed_object_vectors.json`。
- **N1** `src/ndn-lib/src/lib.rs` 加四个 ObjType 常量；四种类型的结构体、校验、身份键、子对象（§5.6）。文件建议：共用结构一个文件，`cyprod` 和 `cyorder` 一个，`cyevent`、`cymail` 各一个。
- **N2** `KnownStandardObject` 加四种，`get_child_objs` 返回子对象；named store 的 `parse_obj_refs` 随之级联。
- **N3** 测试向量：每种至少 3 个合法用例（最小、完整、带 `meta`），和一批非法用例（缺必填字段、空数组、`null`、浮点价格、`gtin` 校验位错、`last4` 不是 4 位数字、`start` 带偏移、`end_date` 早于 `start_date`、超长等），输出到 websdk 的 `tests/record_object_vectors.json`；生成命令写在测试注释里（同 media_meta 向量的做法）。
- **N4** 文档：《标准对象》在 MsgObject 之后加 FeedObject 一章（标明“v1，冻结”，开头写 §4 的定义和“宣告”表，其余内容即本单 §4.2–§4.4），再加共用结构和四种名词的章节（内容即本单 §3.1、§5）；改 §2、§19、§20；`CYFS协议现有标准对象实例.md` 加实例。

### 7.2 buckyos-websdk（W）

- **W0** FeedObject：`src/ndn_types.ts` 的类型（开放值域写成“已知值的联合加 `string`”）、`validateFeedObject`、ObjId 计算，经 `ndn` 命名空间导出；测试读 N0 的向量。
- **W1** `src/ndn_types.ts`：四种名词的 interface、`validate*`、ObjId 计算、`recordKey()`；共用的 Money、Party、Place、Recipient；ISO 4217 小数位表（解析价格文字时用）。
- **W2** 测试读 N3 的向量：Rust 和 TS 算出的 ObjId 相同，拒绝的用例和理由一致。
- **W3** `eventToCalendarRecord(cyevent)`：换成 `buckyos.calendar@1` 的一条（§5.4 末），放在 `src/aiws_schedule.ts` 旁（Q16）。
- **W4** `pnpm run build`（`dist/` 在 Git 里），先于 buckyos 推送。

### 7.3 HomeStation（H，buckyos）

- **H1** 改用 cyfs-ndn 的 FeedObject（§4.1）：`protocol.rs` 删掉 `FeedObject`、`FeedContent`、`FeedSource`、`MediaPart`、`UserStatus`、`FeedMentions`、`FeedReference`、`FeedKind`、`CommentType`、`ContentType` 和对应的上限常量，其余用到它们的 11 个源文件改用 `ndn_lib`；`validate_feed_object` 改成先调 `validate()`，再做 §4.5 的检查。删掉 `test/opendan/fixtures/site/feed_object_vectors.json` 和 `tests/site_feed_vectors.rs`（用例已挪到 N0）。buckyos 的 `Cargo.lock` 跟着更新 ndn-lib。
- **H2** `capture.put` 收随附的名词 `wrapped: { obj_type, object }`：类型和 `content.type` 对应、ObjId 等于 `wraps`、按 N1 的规则校验，存进对象表。`load_local`、`object_dependencies`（`objects.rs:450`、`:493`）认这四种类型和它们的子对象。
- **H3** `serde_jcs_string` 对 `cyevent` 放开浮点数（Q13）。
- **H4** 搜索文字（`FeedObject::search_text` 和索引）加上名词的主要字段：商品名和品牌、活动名和地点、订单里的商品名、邮件主题和发信人。`search_text` 跟着 FeedObject 挪走后，在 HomeStation 里写成函数。
- **H5** Desktop：`src/frame/desktop/src/app/homestation/protocol/feed.ts` 删掉 FeedObject 的类型，改用 websdk 的（W0），`dislike` 随之补上；现有卡片对新的和不认识的 `content.type` 按 `content` 的标题、摘要、封面显示，不报错（专门的卡片属于产品，§9）。
- **H6** 文档：《HomeStation 协议与实现》§2.2 改成指向《标准对象》的 FeedObject 一章，只留 HomeStation 自己的检查；架构 §5.3 注明已经定义成标准对象。

### 7.4 Spider 库与 Agent 浏览器（S，buckyos `src/tools/buckyos-agent`）

- **S1** `lib/site/types.ts`：`RawRecord`（含 `via`）、`SectionSeen`；校验 `extract` 的返回值。
- **S2** `lib/site/jsonld.ts`：从文档里取 schema.org 节点（顶层、数组、`@graph`，取法同 `page_hint`，ABP §7.2），把 `Product` / `Offer` / `AggregateOffer` / `Event` 映射成 `data`；价格文字按币种换成整数。即 `ctx.jsonld`。
- **S3** `lib/site/ics.ts`：手写的 VEVENT 解析（折行、转义、`TZID`、`VALUE=DATE`、`RECURRENCE-ID`、`EXDATE`、`ATTENDEE` 的 `PARTSTAT`、`STATUS`、`SEQUENCE`），全天的 `DTEND` 减一天。即 `ctx.ics`（Q14）。
- **S4** `lib/site/mail.ts`：MIME 解析成 `cymail` 的 `data`、正文和附件。即 `ctx.mail`。用 `postal-mime`（owner 已同意引入，Q14；npm 上 4.2.1 是 MIT-0、没有依赖）；先确认它在 Deno 下以 `npm:` 引入能用，不行就换候选再报 owner。
- **S5** 流水线（§6.4）：记录分支、`act`（§6.3）、FeedObject 的模板（每种类型和 `act` 的标题、摘要，用库的语言）、记录文件（§6.5）；`feed/<source>.json` 的条目加 `type`、`act`、`record`；`capture.put` 带 `wrapped`（送哪些按 Q7）。文章也带 `act`（Q4）。`lib/site/feed.ts` 的 `feedObjectProblems`、`feedObjectId` 删掉，改用 websdk 的（W0），只留 Spider 自己组外壳的 `buildFeedObject`。
- **S6** 核对：§6.3 的版本爆炸保护；`removed` 只认完整列出的地方。
- **S7** 清理：记录按类型保留（默认：商品链最后一次看到后 180 天，订单 2 年，日程结束后 1 年，邮件按 Q10），HomeStation 还 hold 着的不删（同 PSP §5.4）。
- **S8** 样板来源包和离线 fixture（`site-sources/`）：一个带 JSON-LD 的商店商品页（含改价的第二份）、一个没有 JSON-LD 的商店商品页（走 DOM 规则）、一个订单详情页（带地址、支付、费用明细和一份发票）、一份 Google 日历导出的 `.ics`（改期、删除、全天、重复各一条）、一个网页日历页（走 `ctx.read`）、一个 Eventbrite 活动页、一封带附件和内嵌图的原文邮件（脱敏）。`site try --fixtures --no-translate` 离线跑通；离线时 `ctx.read` 用录好的回答（fixture 旁的文件），真实模型在 DV 里跑。
- **S9** 被动记录（Q8）：ABP 加一个和浏览记录同条件、同开关的记录（方法名待定），把 JSON-LD 节点写进 `state/browser/` 下的一个 jsonl；`site` 加一个作业子命令把它们变成记录。
- **S10** `site capture`：页面主体是 `Product` / `Event` 时收成记录（`section: page`）。
- **S11** 订单的文件（Q11）：发票、收据是下载得到的文件就原样存；是网页的存成单文件网页（CDP `Page.captureSnapshot`，MHTML）。存成 PDF 更好看，但 Playwright 的 `page.pdf()` 写明只支持无头 Chromium，Linux 上 Agent 浏览器是有窗口的，实施时再定。先核对 `browser.background_run` 能不能拿到下载的文件。
- **S12** `ctx.read`（§6.2）：每种名词的 JSON Schema（由 W1 的类型生成或手写一份，和校验对得上）；模型调用和计费走 `lib/site/translate.ts`；`limits.translate_tokens_per_day` 改名 `model_tokens_per_day`（`store.ts` 的校验、`spider.json`、花园模板的测试数据一起改）；结果行的 `metrics` 加 `read_tokens`。

### 7.5 手册与文档（M）

- **M1** `reading_sources` 手册（含 `references/extract.md`）：每个来源先保证浏览器这条路走得通，结构化数据是捷径（§6.1）；`records`、`sections`、`via` 的写法和 `section` 的选法；什么时候用 `ctx.read`；装作业时按 §6.6 的表定周期；凭据不进对象和记录。
- **M2** `browser` 手册：主人说“跟踪这个价格”“把这个活动记下来”时用 `site capture`；登录来源的数据怎么向主人报告。
- **M3** PSP（§2 的 `limits` 改名，§3 加记录文件，§3.4 加 `act` 和 `section`，§4.2 的 `records` 和 `ctx.read`，§5.3，§5.4 的 `wrapped`）、ABP（Q8）、`spider_ops` 的检查脚本范本（`read_tokens`），AGENTS.md 的 cmd_skills 表里 Spider 那一行补上新的 `site` 行为，HomeStation 那几处说的“FeedObject 外壳”指向 cyfs-ndn。

## 8. 顺序和验收

顺序：N0（FeedObject）→ N1–N4 → W0–W4 → H1（换类型，现有测试先回到全绿）→ H2–H6 → S1–S8、S11、S12（离线）→ 真实 Zone DV → S9、S10 → M。三个仓库按 cyfs-ndn → websdk → buckyos 的顺序推送。

验收：

1. FeedObject：cyfs-ndn 和 websdk 读同一份向量，ObjId 相同，拒绝的用例一致。换成 cyfs-ndn / websdk 的类型以后，`cargo test -p homestation` 和 `deno test -A lib/ commands/`（`src/tools/buckyos-agent` 下）照样通过。带不认识的 `content.type` 和多余顶层字段的对象经 HomeStation 收下再读出来，ObjId 不变。
2. 四种名词的向量：Rust 和 TS 算出同样的 ObjId；非法用例两边都拒绝，理由一致。
3. 同一份 fixture 连续同步两次，第二次不产生任何 FeedObject。
4. 改价的商品 fixture：只多一条 `changed`，`base_on` 指上一条，摘要写出旧价和新价；记录文件的 `history` 有两版。没有 JSON-LD 的商品页走 DOM 规则，得到的对象和带 JSON-LD 的同一件商品字段对得上。
5. 购物车 fixture 去掉一件 → `removed`；订单 fixture → `cyorder` 的 `added`，地址、支付、费用明细、包裹都在，发票存成 `cyfile` 并由 `documents` 引用；购物车里的东西从来不会是 `cyorder`。
6. `.ics` fixture：改时间 → `changed`；时间窗里删掉 → `removed`；窗外的不判断；只有 `DTSTAMP` 变了 → 不产生；全天活动的 `end_date` 换算正确；IANA 的 `TZID` 原样进 `tz`。网页日历 fixture 用录好的回答走 `ctx.read`，得到同样的日程。
7. 活动页 fixture：介绍存成 Markdown 的 `cyfile`；地点、主办方、票价解析正确；页面改成已取消 → `changed`，`status` 是 `cancelled`。
8. 原文邮件 fixture：字段、附件、内嵌图正确；远程图片没有被请求（看 fixture 服务器的访问记录）；同一封再取一次 → 不产生。
9. HomeStation：带随附名词的 `capture.put` 被收下；类型不对应、ObjId 对不上的被拒；准备资源时取得到图片和介绍；按商品名搜得到。
10. 预算：把 `model_tokens_per_day` 设得很小，用 `ctx.read` 的来源这一次以 `budget` 结束、没读的记录不发布；同一个库里不用模型的来源照常发布。
11. 真实 Zone（`test.buckyos.io`）：一个带 JSON-LD 的公开商店商品页、一个没有 JSON-LD 的商店页、一个 Eventbrite 公开活动、测试账号的 Google 日历（私密 iCal 地址和网页日历各一轮，后者用真实模型走 `ctx.read`）；Gmail 用测试账号在 Agent 浏览器里登录后取 10 封原文。有历史订单的电商账号要 owner 指定，到时再问。结果回写本单。

## 9. 不在本单

- 用这些数据做的产品：比价页、价格曲线、降价提醒、日程视图、邮件视图、历史订单和发票的查看、写评价的入口，以及它们在 Agent 浏览器主页或别的 App 里的位置（owner 说要另起，见 Agent 浏览器产品调整 TODO §9）。本单只保证对象和 FeedObject 撑得起它们：降价提醒就是 `changed` 加价格比较，检查脚本或 HomeStation 的规则可以接上；写评价从订单项的 `review_url` 跳。
- 协议支持：IMAP、CalDAV、Google 日历的 API、商家的订单接口。owner 的原则是先有浏览器这条万能的兜底，协议是后续迭代，用来提速、提准、省 token（§1.2）；IMAP 之于邮件就像 RSS 之于文章。到时它们产出同样的名词对象，只是 `via` 不同。
- 主人自己的网店（owner 和邮件、购买记录一起提到的）：那是卖家一侧，商品卡片已有 E08；店铺后台的订单和库存另起。
- 从邮件里提取订单和活动（订单确认里的 schema.org 标记、邀请邮件的 `text/calendar` 附件）：本单的对象支持，抓取放第二步。
- 写操作：回邮件、答复邀请、下单、加购物车、写评价。
- 更多类型：航班、酒店、快递单、账单、菜谱、招聘、房源。按 §4.2，它们只加名词，不改 FeedObject。
- 名词对象对外发表、跨 Zone 共享（现在都是私人抓取）。
- 汇率：比价时的换算在视图里做，汇率不进对象。

## 10. 待 owner 定的问题（已全部答复）

### 10.1 Q1–Q16（owner 2026-12-04 已答）

owner 的答复是批注原话，原来写在每行下面，挪进了表格。

| 编号 | 问题 | 我的推荐 | owner 答复 | 回写到 |
| --- | --- | --- | --- | --- |
| Q1 | 四种名词各定一个 ObjType，还是用一个通用的 `cyrec`（按 `type` 区分，正文类似 schema.org）？ | 各定一个：字段语义清楚，校验严格，看 ObjType 就知道是什么。以后的航班、快递单也各定。通用对象省的是类型名，校验和子对象遍历仍要按 `type` 分开写 | 按你的建议 | §5：四个 ObjType |
| Q2 | 商品的价格和描述放一个对象，还是拆成稳定的商品和易变的报价两个？ | 一个：每一版多存几百字节的描述，换来少一种类型、少一层引用；价格历史从链上读 | 放一个，系统通过聚合多个包含商品的FeedObject来观察 我看到的 价格变化 | §1.2、§3.3、§5.2：价格变化由聚合包裹同一件商品的 FeedObject 得到 |
| Q3 | 动词用三个机械的 `act` 加 `source.section`，还是用领域动词（`purchased`、`carted`、`received`、`rescheduled`、`cancelled`……）？ | 前者：三个值都能机械判断；领域含义由 `section` 和名词的字段给出（§3.2 的表），以后加类型不用加动词 | 按你的建议 | §3.2 |
| Q4 | Spider 的文章也带 `act` 吗（第一次 `added`，更正 `changed`）？ | 带，统一；Agent 浏览器没有外部用户，breaking change 可以 | OK | §3.2（文章的 `section` 是 `listing`）、S5 |
| Q5 | FeedObject 这次挪进 cyfs-ndn 吗？ | 不挪：HomeStation 的校验、入口、Head 都在它身上，挪动单独做。本单只把名词放进 cyfs-ndn | FeedObject和MsgObject一样都是边走对象，如果MsgObject已经在cyfs-ndn中，feedobject应该放。 这是一个信封，应该是可以冻结设计的 | §4 整节重写；N0、N4、W0、H1、H5、H6；§9 去掉这一条；新出 Q17–Q19 |
| Q6 | 记录放 Spider 库的桶，还是新开一个桶？ | 放 Spider 库（同一套来源、作业、流水线），只是不许把订单、邮件、私人日程授权给花园。邮件附件多了再看配额 | 按你的建议 | §6.5 |
| Q7 | 哪些送进 HomeStation 的 Inbox？ | 商品（购物车、心愿单、跟踪的、页面上看到的）、活动和日程送；邮件和订单这一期不送，留在库里给 Agent 和以后的产品读：邮件量大，Inbox 的扫描要花 token，还会把外人写的文字送进模型（§11） | 按你的建议 | §6.4、§5.3、S5 |
| Q8 | 主人浏览时看到的商品、活动要不要自动记下（只认 JSON-LD）？ | 记，和浏览记录用同一个开关 | 按你的建议 | §6.7、S9 |
| Q9 | 跟踪的范围和频率 | 见 §6.6 | 按你的建议， 跟踪需不需要LLM是决定频率的要素（用LLM有Token预算限制) | §6.6 按用不用模型分两列，额度见 Q20；S12 |
| Q10 | 邮件取哪些、怎么取？ | 收件箱和已发送，从最近 30 天起增量取；用网页邮箱的“显示原始邮件”取原文，不用 IMAP（要应用专用密码，和“Agent 不碰密码”冲突）；≤ 8 MiB 的附件存下来，更大的只记名字、类型、大小；保留 1 年 | 按建议，IMAP类似RSS，是用协议稳定获得邮件对象的方法 | §5.5、§6.1；IMAP 记进 §9 的“协议支持” |
| Q11 | 订单里不收哪些？ | 不收支付方式、卡号尾号、收货地址、电话、买家姓名；物流单号收 | 尽量全，以后这里可能会是用户的Review入口。要关注用户看历史订单的需求（发票什么的都很重要） | §5.3 重写（买家、收件人、账单、支付、费用明细、包裹、退款、发票、评价入口）；§5.1 加 Recipient；S11；§11 |
| Q12 | Google 日历用私密 iCal 地址吗？ | 用。主人登录后由 Agent 从日历设置页取一次，只存在来源作业的状态里，不进任何对象和记录；主人在 Google 那边重置这个地址就失效。它等于一把读日历的钥匙（§11） | 按你的建议，我们现在不接协议而是用AgentBrowser就是想先建立万能的兜底机制，后续迭代加协议支持就是提高速度和准确性，减少Token消耗 | §1.2；§6.1 改成“浏览器兜底、结构化是捷径”，每种对象都有一条浏览器的路；新的 `ctx.read`（§6.2、S12）；验收 11 |
| Q13 | 活动的 `place.geo` 用浮点数（同 `cyfile` 的 `geo`）还是整数微度？ | 同 `cyfile`：已有两边一致的实现；HomeStation 对 `cyevent` 放开浮点数 | 按你的建议 | §5.1、H3 |
| Q14 | iCalendar 和 MIME 的解析是手写还是引依赖？（AGENTS.md：新依赖要和 owner 确认） | VEVENT 手写：用到的属性不多，AIWS 已有 RRULE 子集。MIME 用现成的库（候选 `postal-mime`，许可证和在 Deno 下能否用待查）：手写 MIME 的编码和字符集坑太多 | 按你的建议 | S3、S4：`postal-mime` 4.2.1 是 MIT-0、没有依赖，Deno 下能否用在 S4 开头确认 |
| Q15 | ObjType 的名字：`cyprod`、`cyorder`、`cyevent`、`cymail`？ | 就用这四个 | OK | §5 |
| Q16 | `cyevent` 换成 AIWS 日历一条的 helper（W3）这次做吗？ | 做：很小，能保证两边的字段对得上 | 做 | W3 |

### 10.2 回写时新出的问题（owner 2026-12-04 已答）

| 编号 | 问题 | 我的推荐 | owner 答复 | 回写到 |
| --- | --- | --- | --- | --- |
| Q17 | 只挪 `cyfeed`，还是 HomeStation 的 Head（`cyfhead`）、关注声明（`cyfollow`）、共享评价（`cyfeval`）、消费证明（`cyfproof`）也一起挪？ | 只挪 `cyfeed`（§4.1）：它是信封，Spider、Agent、别的 Zone 都会包它、转发它；另外四种是 HomeStation 协议自己的对象，跟着 HomeStation 的协议演进，冻结它们没有好处 | 只动feed,根据最近的演进feed作为信封更好冻结 | §4 开头、§4.1 |
| Q18 | 值域怎么分封闭和开放（§4.2）？ | `kind`、`comment_type`、`act` 封闭：校验规则依赖它们的值。`content.type`、`source.kind`、`source.section`、`references[].relation`、`publication_category` 开放：加一种名词不用改信封，老的接收方照样收。代价是拼错的值也会被收下，只能靠写的一方（websdk、来源包的校验）发现 | 按你的建议 | §4.2 |
| Q19 | FeedObject 加 flatten 的 `meta`，不认识的顶层字段原样保留吗？ | 加，同 FileObject、MsgObject。没有它，冻结以后任何新增都是 breaking change；老的接收方还会丢掉新字段，再序列化出来 ObjId 就变了 | 按你的建议，不过一个信封对象不应该要经常改。对FeedObject的本质深刻理解，他本身承载的只是一个“观察到xxx的xxx事情发生”这样一个宣告行为 | §4 开头的定义和“宣告”表、§4.2 的 `meta`、N4 |
| Q20 | 翻译和 `ctx.read` 共用一个每日额度（`limits.translate_tokens_per_day` 改名 `model_tokens_per_day`），还是各设一个？ | 共用：少一个配置，主人关心的是这个库一天花多少。代价是读邮件、读日历用得多时会挤掉翻译；`metrics.read_tokens` 让检查脚本看得出来（§6.6） | 按你的建议 | §6.6、S12 |

## 11. 已知风险

- **风控和封号**：程序频繁访问登录着的电商、邮箱，可能触发验证码、临时锁定，甚至封号，损失落在主人的真实账号上。办法是频率低（§6.6），优先用 iCal、原文这类轻的接口，后台标签页一次只取一页；被拦时按 `auth` 停下等主人。
- **提示注入**：邮件、商品描述、活动介绍都是外人写的。结构化解析不经过模型；邮件不进 Inbox 的扫描（Q7）；`ctx.read` 读的页面同样是外人写的。Agent 读邮件时仍会把这些文字放进上下文：按“先能力再安全”记为风险。
- **私密 iCal 地址**等于日历的读权限，泄漏就是日程泄漏。它只在作业状态里，不进对象和记录。
- **价格因人而异**：地区、会员、是否登录、A/B 测试都会让价格不同。比价时要说明是在什么条件下看到的。
- **JSON-LD 不总可靠**：有的网站结构化数据里的价格过期，或和页面上的不一致。要不要在核对里拿它和页面上显著位置的价格文字对一下，实施时再定。
- **易变字段漏排除会导致版本爆炸**：§6.3 的保护只兜得住一部分。
- **日历时间窗的边**：活动被改到窗口之外，看起来就像被删了（判成 `removed`）。iCal 不能单条查询，只能扩大窗口；先记为风险。
- **网站条款**：自动抓取可能违反部分网站的使用条款。数据只给主人自己用，不对外发表（§9）。
- **存储**：邮件的原文和附件占空间，Spider 桶的配额是 8 GiB。
- **订单里的个人信息**（Q11 要求收全）：收货地址、电话、账单地址、卡号末四位、发票都进了 Spider 桶，Agent 能读。它们不送 HomeStation、不能授权给花园（§6.5），但桶本身没有更细的权限。按“先能力再安全”记为风险。
- **冻结的信封改起来贵**：§4.3 的字段一旦冻结，再改就是 breaking change。挪进 cyfs-ndn 之前按 §4.3 逐个过，向量覆盖开放值域和 `meta` 的保留（N0）。
- **`ctx.read` 的花费和准确性**：网页日历、网页邮件这类页面每次同步都要模型读，频率按 §6.6 放慢，额度用完就停；模型读错的字段会变成一次假的 `changed`，§6.3 的版本爆炸保护只兜得住成批的。
- **同一封信两条链**：一个来源从“读网页”换成“取原文”时，同一封信会出现两次（§5.5）。

## 12. 实施记录（2026-12-04）

三个仓库都没提交。基线同本单开头。buckyos 里 `src/frame/lib_opendan/src/notify.rs` 和 `tests/notify.rs` 的改动不属于本单（同机别的会话改的），提交时别带上。

### 12.1 做了什么

**cyfs-ndn（N0–N4）**

- **N0** `src/ndn-lib/src/feedobj.rs`：`FeedObject` v1 按 §4.3。
  - 封闭值域（`kind`、`comment_type`、`act`）是 serde 枚举；不认识的值先在原始 JSON 上拒绝，报“must be one of …”。
  - 开放值域（`content.type` 等）是“已知值加 `Unknown(String)`”，原样写回。
  - 顶层多出来的字段进 flatten 的 `meta`，再序列化 ObjId 不变；嵌套的多余字段按“不是规范形式”拒绝。
  - `validate()` 按 §4.4。`from_json_value_checked()` 的顺序同 MsgObject：拒绝浮点 → 封闭值域 → 原样算 ObjId → 解码 → 校验 → 重新序列化后比对 ObjId。
  - 没加 `to_jwt`、`verify_*`：HomeStation 的签名、验签是通用的（`sign.rs`）。
- **N1** 共用部分在 `record_common.rs`（Money、Party、Place、Recipient 和共用的检查）。名词：`prodobj.rs`（`cyprod`、`cyorder`）、`eventobj.rs`、`mailobj.rs`。
  - 每种都有 `validate()`、`from_json_value_checked()`、`identity_key()`、`child_objs()`。
  - 名词里的枚举存成 `String`，好让 TS 报一样的错误文字。
- **N2** `KnownStandardObject` 加 `Feed`、`Product`、`Order`、`Event`、`Mail`，`get_child_objs` 返回子对象。`named_store/src/test_gc.rs` 加一个级联用例：FeedObject → `cyprod` → 图片 `cyfile` → chunk，递归 pin 保住整条。
- **N3** 向量在 `feedobj_tests.rs`、`record_tests.rs`。设了 `NDN_OBJECT_VECTORS_DIR` 时写出 websdk 的两份：
  - `tests/feed_object_vectors.json`：22 个合法、37 个非法，含原来 HomeStation / Spider 那份的用例。
  - `tests/record_object_vectors.json`：19 个合法、78 个非法；合法的带 `identity_key`。
  - 生成命令写在测试注释里：`cd cyfs-ndn/src && NDN_OBJECT_VECTORS_DIR=<websdk>/tests cargo test -p ndn-lib --lib -- feed record`。
- **N4** 《CYFS 标准对象》：
  - §2 的表加五行。
  - 新 §18 FeedObject：v1 冻结、“宣告”表、值域、`act`、字段规则、校验、签名、子对象、例子。
  - §19 共同规则，§20–§23 四种名词。原来的 PackageMeta、子对象遍历、Rust 参考顺延成 §24–§26。
  - 《CYFS协议现有标准对象实例》加 §2.9–§2.13 五个实例，ObjId 用 sha256 核过。

**buckyos-websdk（W0–W4）**

- **W0** `src/feed_object.ts`：
  - 类型：开放值域写成“已知值的联合加 `string & {}`”。
  - 函数：`validateFeedObject`、`feedObjectFromJsonChecked`、`feedObjectId`、`feedCommentTarget`、`feedChildObjs`，以及标签和提及的检查。
  - 检查顺序和错误文字同 Rust。解码的公共部分在 `src/internal/json_shape.ts`。
- **W1** `src/record_objects.ts`：
  - 四种名词和 Money / Party / Place / Recipient。
  - `validate*`、`*FromJsonChecked`、`recordObjectFromJsonChecked`、`recordObjectId`、`recordKey`、`recordChildObjs`。
  - 写对象用的工具：`currencyMinorUnits`（ISO 4217 小数位表）、`moneyFromDecimal`、`gtinCheckDigitOk`、`normalizeGtin`、`recordSiteOf`、`cleanLine`、`cleanPara`、`pruneEmpty`。
  - 都经 `ndn` 命名空间导出。
- **W2** `tests/feed_record_objects.test.ts` 读两份向量：ObjId 和身份键两边相同，拒绝的用例和理由一致，168 个用例全过。
- **W3** `src/aiws_event_record.ts`：`eventToCalendarRecord(event, objectId, { tz })` 把 `cyevent` 换成 `buckyos.calendar@1` 的一条。
- **W4** `pnpm run build` 已跑。`dist/` 跟着变了，新增和删除的都是构建产物。

**HomeStation（H1–H6）**

- **H1** `protocol.rs` 删掉自己的 FeedObject 一族，改成 `pub use ndn_lib::…`。
  - 只属于 HomeStation 的方法放在 `FeedObjectExt`：`comment_target_key`、`content_parts`、`search_text`、`to_value`。
  - `validate_feed_object` = `validate()` 加入口地址的检查。其余文件跟着改名（`CommentType` → `FeedCommentType` 等）。
  - 转发（`publish_share`）：`source` 去掉 `section`；带 `full` 时保留和被包住的名词对应的 `content.type`。
  - 删了 `tests/site_feed_vectors.rs` 和 `test/opendan/fixtures/site/feed_object_vectors.json`。
  - 本地编译经 `src/.cargo/config.toml` 的 `[patch]` 指向旁边的 cyfs-ndn。这个文件不进 Git。
- **H2** `capture.put` 收 `wrapped: { obj_type, object }`（`spider.rs` 的 `wrapped_record`）。
  - 要求：类型是四种之一、和 `content.type` 对应、按 cyfs-ndn 的规则校验、ObjId 等于 `wraps`。
  - 同一个事务里先存名词，再存 FeedObject。没带 `wrapped` 时（重送），包住的名词必须已经在库里。
  - `objects.rs`：`load_local`、`object_dependencies`、`object_id` 认这四种（`RECORD_TYPES`、`check_record`）。转授权（`grant`）也递归进去。
- **H3** `serde_jcs_string` 对 `cyevent` 放开浮点数，只用在 `place.geo`。
- **H4** 搜索文字：
  - `record_search_text` 取商品名和品牌、活动名和地点、订单里的商品名、邮件主题和发信人。
  - `feed_search_text` = FeedObject 的文字加包住的名词的文字。建索引和 `selection.rs` 的搜索都用它。
  - 测试：`tests/captures.rs` 加 `captures_carry_their_records`。
- **H5** Desktop `homestation/protocol/feed.ts` 删掉自己的 FeedObject 类型，改用 websdk 的 `ndn.FeedObject` 等，`dislike` 随之有了。卡片、详情、瓦片布局遇到不认识的 `content.type`，按标题、摘要、封面显示。
- **H6** 改了《HomeStation 协议与实现》§2.1、§2.2、§5.6，和架构 §5.3。

**Spider 与 Agent 浏览器（S1–S12）**，在 `src/tools/buckyos-agent` 下（S9 的服务端在 opendan）：

- **S1** `lib/site/types.ts`：
  - 新类型：`RawRecord`、`RecordDraft`、`SectionSeen`、`RawDocument`。
  - `Extracted` 加 `records`、`sections`；`FeedItem` 加 `type`、`act`、`record`、`section`。
  - `extract` 的返回值在 `extract.ts` 里校验。
- **S2–S4** 三个解析器：
  - `lib/site/jsonld.ts`，即 `ctx.jsonld`。
  - `lib/site/ics.ts`，即 `ctx.ics`。
  - `lib/site/mail.ts`，即 `ctx.mail`。`deno.json` 加了 `npm:postal-mime@4.2.1`，Deno 下可用。
- **S5–S7** `lib/site/records.ts`：
  - 顺序：存文件 → 校验名词 → 链和 `act` → 版本爆炸的保护 → 组 FeedObject（标题、摘要的模板有 en / zh / ja）→ 写记录文件和 `feed/<source>.json`。
  - 按类型保留和清理在 `cleanRecords`，删之前问 `capture.held`。
  - `pipeline.ts` 把它接进 `site sync`。商品和活动带 `wrapped` 送 HomeStation；送不到的连同记录记进 `hs_pending.json`。
  - `feed.ts` 删掉自己的校验，改用 websdk 的。文章也带 `act` 和 `section: listing`（Q4）。
- **S8** 五个样板来源包。站点和数据都是编的，fixtures 是手写的：
  - `shop-example`：购物车、订单、发票；没有 JSON-LD 的商品页走 DOM 规则。
  - `www-eventbrite-com`：主办方的公开活动。
  - `calendar-google-com`：私密 iCal 地址。
  - `calendar-google-com-week`：网页日历，走 `ctx.read`。
  - `mail-google-com`：原文邮件。

  改过的页面在各自的 `fixtures/variants/`。`lib/site/records_test.ts` 拿它们走验收 3–8 和 10。
- **S9** 被动记录：
  - opendan 一侧：`src/frame/opendan/src/browser/things.rs`、`things_page.js`，kRPC `browser.things`（ABP §7.3）。
  - Spider 一侧：`site things`（`lib/site/things.ts`），作为 Goal 作业 `site-things` 每 3600 秒跑一次。
- **S10** `site capture`：页面主体是 `Product` / `Event`、又没有文章类的 JSON-LD 时，收成 `_found` 的记录，`section: page`（`captureRecord`）。
- **S11** 订单的单据：`ctx.browser` 的脚本用 `request`（带浏览器的 Cookie）取下载的文件，以 base64 返回；网页单据用 CDP `Page.captureSnapshot` 存成 MHTML。例子是 `shop-example/order.mjs`。没做 PDF。
- **S12** `lib/site/read.ts`，即 `ctx.read`：
  - 每种名词一份严格的 JSON Schema。用翻译的同一个模型，和翻译共用 `model_tokens_per_day`。
  - `site try --record` / `--fixtures` 录放模型的答复（`fixtures/read/`）和浏览器的答复（`fixtures/browser/`）。
  - `metrics` 加 `records`、`read_tokens`。

**手册与文档（M1–M3）**

- **M1** `reading_sources`：
  - `SKILL.md` 讲到产出记录的来源。
  - `references/extract.md` 新的“Things”一节：`records`、`sections`、`via`，易变字段，什么时候用 `ctx.read`，按 §6.6 的表定周期，凭据不进 fixture 和记录。
  - `references/handover.md`：`site-things` 作业。
- **M2** `browser`：
  - “盯这个价格”“记下这个活动”用 `site capture`。
  - 登录来源的数据只报类别和数量。
  - 看过的商品和活动跟着浏览记录的开关走。
  - `references/reading.md`：移除来源后，它的记录留在库里。
- **M3** 协议文档：
  - PSP：§1、§2、§3.2、§3.4，新 §3.7 记录，§4、§4.2，§5 的表，§5.1–§5.4、§5.7，新 §5.8 `site things`。
  - ABP：`browser.things`，§7.1 写单据怎么取。
- **M3** `spider_ops`：
  - 检查脚本范本加一条：每周看一次最费模型的来源（`read_tokens` ≥ 10 万）。
  - SKILL 加对应的一行和“A source reads with the model”一节，加 `site-things` 作业，以及 `program`（版本爆炸）和 `budget` 两种结果。
- **M3** 其他：
  - `garden_build` 的 `references/template.md` 和花园模板 README：feed 里有记录，花园只显示文章。
  - `src/tools/buckyos-agent/readme.md` 的 `site` 一节。
  - AGENTS.md cmd_skills 表的 Spider、Agent 浏览器两行。

### 12.2 和本单不同的地方

**对象和向量：**

- §5.2 商品例子的 `gtin` 原来是 `00812345678905`，校验位不对，已改成 `00812345678901`。错的那个进了非法向量。
- 浮点数的向量用 `129.5`。`129.0` 经 JS 解析后是整数，看不出是浮点，所以只留在 Rust 自己的测试里。
- 向量覆盖不到的两处小差别：Rust 的 `u32` 下标，TS 不查上限；必填字段给 `null` 时两边都拒绝，但错误文字不同。
- W3 的 `ext.source` 多带了 `recurrence_id`：重复日程的单次改动要靠它区分。

**Spider：**

- 记录在 `feed/<source>.json` 里的条目 id 是链 id（`sha16(section + "\n" + 身份键)`），不是记录 id。同一个东西在购物车和订单页是两条链、两个条目。
- FeedObject 的标题、摘要模板只做了 en / zh / ja，别的语言用 en。
- `ics.ts`：
  - 不是 IANA 名字的 `TZID`（Windows 的时区名等）按浮动时间处理，不带 `tz`。
  - `LOCATION` 带数字和逗号时当地址，否则当地名。这是启发式。
- 只产出记录的样板来源包 `kind` 写 `blog`。`kind` 只决定默认周期，所以没为记录新加一种。
- `site try --fixtures` 现在也重放浏览器的答复（`recordedBrowser`）。原来手册说它不重放浏览器。
- 花园模板只显示 `type: "article"` 的条目（`app.js` 的 `articles()`）。
- 产出订单、邮件、主人日历的来源，`site garden grant` 直接拒绝（`privateRecords`），不只是不推荐。
- `_found` 的记录没变时，也把存着的那一版再送一次 HomeStation。HomeStation 上次没收到时靠它补上。

**Agent 浏览器（S9）：**

- `browser.things` 写在 ABP §7.3，和浏览记录同一节；没有新开 §7.4，因为 §7.4 是登录记录。
- 浏览器每次 housekeeping 对主人看着的页面跑一次页面脚本，不阻塞那一轮；同一页至多问 3 次。
- 保留 90 天、至多 2000 条；`visits_clear` 一起清。
- 被动记录每页只取第一样东西，一页一个记录；商品列表和 `itemListElement` 里的不取。

**检查脚本：**

- 一周的窗口从第一次看到 `read_tokens` 起算。
- 只有真的叫醒 Goal 才开始新的一周。这一轮先发了通知、没叫醒时，窗口保留，下一轮再叫。

### 12.3 验证

**cyfs-ndn**

- `cargo test -p ndn-lib --lib`：98 过、1 失败。失败的是 `media_meta::tests::test_real_samples`，实施前就有，见 12.6。
- `cargo test -p named_store --lib test_gc::test_recursive_pin_on_feed…`：过。

**websdk**

- `npx jest tests/feed_record_objects.test.ts`：168/168。

**buckyos，Rust**

- `cargo test -p homestation`：21 组 98 个全过。
- `cargo test -p opendan --lib`：`browser::things` 3 个、`service::` 11 个都过。
- 真 Chromium 的 `browser::tests::the_products_and_events_the_owner_looks_at_are_kept`（`--ignored`）过。
- `cargo build -p opendan` 没有新警告。

**buckyos，TS 与手册**

- `src/tools/buckyos-agent` 下 `deno test -A lib/ commands/`：200/200。`deno check` 干净。
- 11 个样板 `site try <dir> --fixtures --no-translate` 都过。
- 花园模板 Playwright 81/81。
- `deno test -A --no-config goal_checks/spider_ops_check_test.ts` 6/6；`check.ts` 的 `deno check` 干净。
- Desktop `tsc -p tsconfig.app.json --noEmit` 干净；HomeStation e2e 82/83，失败的一个实施前就有，见 12.6。

**用公开网页离线核对解析**（这不是验收 11）：

- IKEA 一个商品页 → 合法的 `cyprod`，价格、品牌、变体、评分都对。
- Eventbrite 一个公开活动页 → 合法的 `cyevent`。它的 `streetAddress` 已经含城市，原来地址会重复，这一轮修了。
- Google 公开的美国节假日 `.ics` → 317 个日程全部合法。
- REI、Patagonia、B&H、Allbirds 和几个 Shopify 店对普通请求回 403 或空页面：这些店只能走浏览器。

### 12.4 没做、没验证的

- **验收 11（真实 Zone）没做**，没部署到 `test.buckyos.io`。
  - 要登录的几项（Google 日历的私密地址和网页日历、Gmail 取 10 封原文），需要 owner 用测试账号在 Agent 浏览器里登录。
  - 有历史订单的电商账号还要 owner 指定。
  - 验收 9 的“准备资源时取得到图片和介绍”只在 HomeStation 的单元测试里验过。
- 网页日历用真实模型走 `ctx.read` 没跑过，只有录好的答复。
- 被动记录的页面脚本只有真 Chromium 的单元测试，假浏览器测不了；在真实 Zone 上开着浏览记录走一圈也没做。
- 订单单据存成 PDF 没做（§7 S11 说实施时再定）。现在存的是原文件或 MHTML。

### 12.5 实施时新发现的缺口

- 记录文件和 `_data/rf/` 的文件不带桶的过期时间。来源被移除（`site source rm`）或换了维护者以后，它的记录留在桶里，没有兜底清理。
- 被核对拒掉的记录，已经存下的图片、附件不删，成了孤儿文件。
- 没有 Message-ID 的邮件，文件目录用原文的散列，和记录 id 不同。只是文件缓存命中不了，不影响结果。
- 主办方列表里的活动结束后会从列表消失，被判成 `removed`。§6.6 的“活动结束 7 天后停”没有单独实现。

### 12.6 实施前就有的失败

**cyfs-ndn**

- `media_meta::tests::test_real_samples`：本机 `media_samples` 目录的问题，基线上同样失败。
- `cargo check --workspace --tests` 编 `fs_daemon` 时，`fuser` 的 build script 失败：本机没有 libfuse 开发包。加 `--exclude fs_daemon` 能过。

**websdk**

- file_meta 的 `dk10000.pdf` 用例：同样是本机样本的问题。

**buckyos**

- Desktop e2e `homestation.compose.spec.ts:389` 在手机上找 `hs-publish-open`，现在的标签栏是 `floating-tab-publish`。
- opendan：
  - `browser::tests::sign_ins_are_noticed_checked_and_forgotten` 稳定失败，`sign_ins.rs` 没动过。
  - `a_background_run_that_does_not_end…` 并行时偶发失败。
  - 默认并行跑 `cargo test -p opendan --lib` 有一批负载导致的失败，单独跑都过。

### 12.7 推送顺序

1. **cyfs-ndn**：提交，推送 main。
2. **websdk**：提交（含 `dist/` 和两份向量），推送。Desktop 链接本地 websdk；`rootfs/libexec/buckyos-tool/` 是从它构建的（不进 Git）。
3. **buckyos**：
   1. 删掉 `src/.cargo/config.toml` 里 cyfs-ndn 那段 `[patch]`。
   2. `cargo update -p bucket_store -p named_store -p ndn-lib -p ndn-toolkit -p s3_gateway -p package-lib -p fs_meta`。
   3. 再跑一遍 `cargo test -p homestation`。
   4. 提交时不带 `src/frame/lib_opendan/` 的 notify 改动。
