# Spider Library Protocol

Spider 库（原站 Spider）的契约：用户 Spider 桶里的数据、来源包、`site` 命令、送进 HomeStation 的约定、阅读记录。设计依据见 [原站 Spider 与秘密花园分离 TODO](<../../../notepads/spider-garden-split-todo.md>) §3（跨包契约在 §3.12），记录（商品、订单、活动、邮件）见 [Agent 浏览器抓取的标准对象 TODO](<../../../notepads/agent-browser-capture-objects-todo.md>) §6；来源包、流水线最早的设计在 [Agent 浏览器二期 TODO](<../../../notepads/agent-browser-phase2-todo.md>) §4。浏览器一侧的 kRPC（`browser.background_run`、`browser.page_hint`、`browser.visits`、`browser.things`）在 [Agent Browser Protocol](<Agent Browser Protocol.md>) §2、§7；Goal 作业在 [Agent State Protocol](<Agent State Protocol.md>) §9.9；HomeStation 一侧（`capture.put`、`capture.held`、`sources.list`、`rules.*`、Agent 调用的鉴权、花园读取接口、事件）在 [HomeStation 协议与实现](<../../homestation/HomeStation 协议与实现.md>)。

消费方：`site` 命令（`src/tools/buckyos-agent/commands/site.ts`、`lib/site/`）、HomeStation（读这个桶、收 FeedObject、给花园提供读取接口）、花园 App（默认模板 `src/tools/buckyos-agent/garden-template/`）、Desktop 的「Agent 浏览器」App、来源包的作者（Agent）。

共用的样例在 [`fixtures/site/`](../../../test/opendan/fixtures/site/)：`spider.json`、`feed.json`、`article.json`、`reading.json`、`read_batch.json`。TS、Rust、Desktop 的测试读同一份。FeedObject 和四种名词的校验、ObjId 向量在 cyfs-ndn（`ndn-lib` 的 `feedobj_tests.rs`、`record_tests.rs`）和 websdk（`tests/feed_object_vectors.json`、`tests/record_object_vectors.json`）。

## 1. 名词

| 名词 | 含义 |
| --- | --- |
| Spider 库 | 一个用户一个，在 HomeStation 为这个用户声明的桶里（§2）。它没有页面：文章经 `capture.put` 进 HomeStation 的 Inbox，花园经 HomeStation 的读取接口读它 |
| 来源（source） | 主人长期阅读的一个网站或它的一个栏目。`<source>` 是它的 id：`[a-z0-9-]`，1–48 个字符，不以 `-` 开头或结尾；缺省取主主机名的 `<site>`（Agent Browser Protocol §5.1） |
| 保留来源 `_found` | 不属于任何来源、一次性收进来的网页（搜索找到的一篇，`site capture`，§5.7），和主人在 Agent 浏览器里看过的商品、活动（`site things`，§5.8）。它不在 `spider.json` 的 `sources[]` 里，没有来源包和来源作业，不能授权给花园；只有文章、记录和 `feed/_found.json` 用这个名字 |
| 来源包 | 取一个来源的程序和它的说明，一个目录（§4） |
| 文章 | 收录的一篇内容。`<article>` 就是规范化网址的 `<page>`（Agent Browser Protocol §5.1）：SHA-256 的前 16 个十六进制字符，向量在 [`fixtures/reflow_vectors.json`](../../../test/opendan/fixtures/reflow_vectors.json) |
| 记录 | 来源里看到的一样结构化的东西：商品、订单、活动、邮件，即 cyfs-ndn《CYFS 标准对象》§19–§23 的 `cyprod`、`cyorder`、`cyevent`、`cymail`（下称名词）。按名词的身份键认同一样东西，一样东西一个记录文件（§3.7） |
| 链 | 一样东西在一个来源的一处（`section`：商品页、购物车、订单、日历、列表……）的出现，`(来源, section, 身份键)`。每条链各自产生 `act`：`added`、`changed`、`removed`（§3.7） |
| 花园 | 主人自己的一个 `static-web` 或 `script` App，按 `spider.json` 的 `gardens` 读授权给它的来源（§3.1、§6） |
| 维护者 | 现在维护这个库的 Agent 和它的 Goal（Spider 维护 Goal），记在 `spider.json` 的 `maintainer` |

三样东西分开：来源包的源码在维护者的工作区；装进桶里和 Goal 作业里的是运行副本；内容归用户，在桶里。花园的源码在建它的 Work 的工作区，发布出去是一个 App。

## 2. 桶和 key

桶 `user/homestation/<用户>/spider`（HomeStation 声明，`buckyos_api::HOMESTATION_BUCKET_SPIDER`：用户桶、`app_data`、配额 8192 MiB、不开版本）。

谁能写：

- Agent（作业、Work、Goal）：主人的按用户桶可读、可建、可写，不能删（nfs-server 的 `AgentPolicy`）。删不掉时 `site` 把这个 key 的过期时间改成现在，由桶收走（§5.4）。
- 主人（Desktop）：RBAC 的 `users` 规则，什么都能做。
- HomeStation 服务：自己 appid 的桶，什么都能做。它读 `_data/`，写 `_read/`。

| key | 写的人 | 内容 |
| --- | --- | --- |
| `_data/spider.json` | Work、主人的 UI 会话、App（主人）、Goal（只改参数，不改 `gardens`） | 库的定义（§3.1）。写入带 `If-Match`（第一次带 `If-None-Match: *`） |
| `_data/feed/<source>.json` | 这个来源的作业；`feed/_found.json` 是 `site capture` | 状态和最近的条目（§3.2）。一次同步里最后写它 |
| `_data/a/<article>.json` | 同上 | 文章（§3.3） |
| `_data/md/<article>.md` | 同上 | 译文的 Markdown，FeedObject 的 `wraps` 指向它 |
| `_data/img/<sha256>.<ext>` | 同上 | 图片，以存下来的字节的 SHA-256（64 个十六进制字符）命名，带 `immutable` |
| `_data/r/<type>/<record>.json` | 来源的作业；`_found` 的是 `site capture`、`site things` | 记录文件（§3.7）。`<type>` 是 `product`、`order`、`event`、`email`，`<record>` 是身份键 SHA-256 的前 16 个十六进制字符 |
| `_data/rf/<type>/<record>/<sha16>.<ext>` | 同上 | 记录的文件：图片和小图、长正文（`.md`）、邮件原文（`.eml`）、邮件的 HTML 和附件、订单的单据；以字节 SHA-256 的前 16 个十六进制字符命名，带 `immutable` |
| `_data/reading.json` | 汇总作业（`site reading --compact`） | 阅读汇总（§3.6） |
| `_read/<yyyymmdd>/<ulid>.json` | HomeStation（花园读取接口的 `POST _read`） | 花园页面上报的一批阅读记录（§3.6），90 天过期 |
| `_src/<source>/<version>/**` | `site source put` | 来源包的副本（换维护者时取回），`<version>` 是 `s<n>` |

- 写入顺序保证读的人不会看到半成品：图片、Markdown、文章先写，`feed/<source>.json` 后写；文章写完才送进 HomeStation（§5.4），它准备资源时按 ObjId 取得到 `wraps`、`cover`、`media`。记录同样：`_data/rf/` 先写，记录文件和 `feed` 后写，再送 HomeStation。
- `_data/a/`、`_data/md/`、`_data/img/` 下的对象写入时带过期时间（`fetched_at` 加 181 天；图片每次被再次引用时顺延）。作业按保留期删得更早，过期只是兜底：来源被移除、换了维护者、删不掉之后留下的对象靠它清掉。`_data/r/`、`_data/rf/` 不带过期时间（记录的图片一直被同一个记录引用，不会再写一次来顺延）：只靠作业按 §3.7 的保留期清理，来源被移除后它的记录留在桶里。
- `_data/` 下的 JSON 是 UTF-8、对象在最外层、带 `schema` 字段（`_read/` 下的文件是上报的数组原样）。时间一律是毫秒时间戳（FeedObject 里的 `iat` 除外，它是秒）。
- 原来的重排桶 `user/control-panel/<用户>/reflow` 随重排下线（2026-12-02）不再使用：新激活的 Zone 不再声明它，已有 Zone 里的兜底页和二期个人站的数据（`index.html`、`_app/`、`_data/site.json`、`_data/events.json`）不迁移、不专门清理，没有人再读。

## 3. 数据

### 3.1 `_data/spider.json`

```json
{
  "schema": "buckyos.spider/1",
  "language": "zh-CN",
  "owner_did": "did:bns:alice",
  "topics": ["国际", "科技", "体育"],
  "sources": [
    { "id": "news-yahoo-co-jp", "title": "雅虎日本", "home_url": "https://news.yahoo.co.jp/",
      "match": [ { "host": "news.yahoo.co.jp" } ], "lang": "ja", "kind": "news", "needs": "http",
      "job": "src-news-yahoo-co-jp", "version": "s1", "every_secs": 1800, "max_new": 20, "keep_days": 30, "comments": 10,
      "state": "active", "note": null, "added_at": 1764000000000, "added_by": "work:ws-…" }
  ],
  "upgrades": [],
  "reading": { "enabled": true },
  "limits": { "model_tokens_per_day": 1000000 },
  "maintainer": { "agent": "did:bns:jarvis.alice", "goal_id": "g-…" },
  "gardens": {
    "garden-news.alice.bns.did@alice": { "title": "日本和科技", "sources": ["news-yahoo-co-jp"], "login": false,
                                         "granted_at": 1764000000000, "granted_by": "did:bns:jarvis.alice" }
  },
  "updated_at": 1764000000000,
  "updated_by": "did:bns:jarvis.alice"
}
```

- `language` 是库的语言（BCP 47），译文用它。`owner_did` 是主人的 DID，FeedObject 的 `publisher` 取它。
- `topics` 是归类用的标签表，至多 16 个；文章的 `tags` 只会是其中的值。
- `sources[]`：
  - `match[]` 是 Agent Browser Protocol §5.1 的匹配规则（`host`、可选的通配 `path`）：一个网址属于第一个匹配它的来源。
  - `kind`：`news | blog | forum`；`needs`：`http | browser | login`（§4.1）。
  - `job`：这个来源的 Goal 作业 id，`src-<source>`。`version`：桶里 `_src/<source>/` 的当前版本。
  - `every_secs`、`max_new`、`keep_days`、`comments`：同步间隔（≥ 300）、一次最多发布的新文章、文章保留天数、每篇收的评论数（0 关闭，至多 10）。缺省按 `kind`：新闻 1800、博客 21600、论坛 3600；`needs` 是 `login` 时缺省 21600；`max_new` 20、`keep_days` 30、`comments` 10。读过的文章保留 180 天，HomeStation 还 hold 着的不删（§5.4）。
  - `state`：`preparing`（Work 正在接入）、`active`、`paused`（主人暂停，作业停用）、`failed`（接入没成功，`note` 是原因）。作业不写这个字段。
  - `added_at`、`added_by`：第一次 `site source put` 的时刻和人，以后再 `put` 不变。`added_by` 是 `goal:<goal_id>`（Goal 加的：`--goal` 或环境里的 `OPENDAN_GOAL_ID`）、`work:<会话 id>`（Work 加的）、`session:<会话 id>`，不在会话里时是写入者的 DID。
  - `added_for`（可选）：为什么加的，一行字，`site source put --for` 写，以后的 `put` 不带 `--for` 时不变。画报单里 HomeStation Goal 为一个 Topic 加来源时写 Topic 的名字；「Agent 浏览器」的来源列表对 `added_by` 是 `goal:` 的来源显示“Agent 为 <added_for> 加的”（没有 `added_for` 时“Agent 加的”）。
- `upgrades[]`：升级请求，`{ "id", "source"?, "title", "summary", "file", "goal_id", "opened_at", "state": "open" | "accepted" | "dismissed" | "closed", "decided_at"? }`。`id` 是短名；`file` 是工作区里那份说明的路径；带 `source` 的显示在那个来源上。Goal 用 `site upgrade open` 写，主人在 App 里点“升级 / 暂不”改 `state`，Work 做完用 `site upgrade close`。至多留 50 条，`closed`、`dismissed` 的超过后删旧的。请求处在哪一步不另记字段，由这几项推出来：`accepted` 而同一个 `source` 后面还有一条 `open` 的请求，是“等主人对新请求作决定”（一次升级要做的比主人同意的多时，Work 不改范围外的东西，用同一个 `source` 另开一条）；主人对后一条点“暂不”，前面同一 `source` 的 `accepted` 请求一起记成 `dismissed`；点“升级”时固定消息带 `Widens: <前面那些请求的 id>`，Work 做完把它们一起 `close`。Work 报告的 `result.upgrade` 是它所做请求的 `id`，App 按它找到这条请求的 Work；`result.upstream` 有内容表示“等上游修复”（请求保持 `accepted`）。通知的幂等键是 `upgrade:<goal_id>:<id>`，链接 `/?agent_browser=<agent>&upgrade=<id>`：主人作决定时 App 把它置已读，`site upgrade close` 之后按这个键取回并撤回，原因 `resolved`。
- `reading.enabled`：阅读记录的开关（缺省开）。关着时花园不上报。
- `limits.model_tokens_per_day`：这个库的作业每天用于翻译和 `ctx.read`（§4.2）的 token 上限，两者共用，缺省 1000000；交接时写成它和 Goal 周期预算一半中较小的那个。
- `maintainer`：现在维护它的 Agent 和 Goal。没有时是 `null`。
- `gardens`：花园能读哪些来源。
  - key 是花园 App 的 AppInstanceId（`<AppId>@<用户>`），至多 32 个。AppId 是 AppDID 写成主机名（buckyos-api `app_identity.rs`）：默认模板的 AppDID 是 `did:bns:garden-<name>.<主人>`，AppId 就是 `garden-<name>.<主人>.bns.did`。
  - `sources` 只能是 `sources[]` 里有的 id；删来源时从各花园里一起去掉。可以是空的。
  - `login`：不是主人的访客能不能读 `needs` 是 `login` 的来源。主人自己总能读。
  - `title` 是 `sources.json` 里给花园的标题；`granted_at`、`granted_by` 是最近一次授权的时间和人。
  - 只有主人的会话和 Work（用主人给的话）写它，Goal 不写。HomeStation 的读取接口按它判定（HomeStation 协议与实现）；访客能不能用这个 App 是 App 可用性策略的事。
  - `site garden grant` 只授给已经装好、AppDoc 的 `categories` 声明了 `garden` 的 App（§6）。App 卸载不会动这里：卸载的一方撤销它的授权（`site garden revoke`；Desktop 卸载花园 App 时用 `revokeGardenGrants`，`src/frame/desktop/src/app/agent-browser/site/gardens.ts`），否则以后同一个 AppInstanceId 的 App 不用授权就能读。
- 来源的**显示状态**由三处合成，按顺序取第一个成立的：`spider.json` 里是 `paused` → `paused`；有 `state` 为 `open` 的升级请求指着它 → `needs_upgrade`；`spider.json` 里是 `preparing` 或 `failed` → 照原样；否则取 `feed/<source>.json` 的 `status.state`（没有这个文件是 `preparing`）。

### 3.2 `_data/feed/<source>.json`

```json
{
  "schema": "buckyos.site.feed/1",
  "source": "news-yahoo-co-jp",
  "status": { "state": "ok", "checked_at": 1764001800000, "published_at": 1764001800000, "error": null, "pending": null, "login_url": null },
  "items": [
    { "id": "0123456789abcdef", "type": "article", "act": "added", "object_id": "cyfeed:…", "url": "https://news.yahoo.co.jp/articles/…",
      "title": "<译文标题>", "summary": "<译文摘要>", "image": "_data/img/<sha256>.jpg",
      "tags": ["科技"], "published_at": 1764000000000, "fetched_at": 1764001700000, "rev": 1 }
  ],
  "updated_at": 1764001800000
}
```

- `status.state`：`preparing`（还没有通过核对的同步）、`ok`、`failed`、`needs_login`。
- `checked_at`：最近一次**通过核对**的检查时间，没有新文章也算；跑完但没通过核对不更新。`published_at`：最近一次发布新文章的时间。
- `error`：`{ "kind": "transient" | "auth" | "program" | "config", "message", "at" }`，最近一次失败；成功后清成 `null`。`login_url` 只在 `needs_login` 时有。
- `pending`：有文章取到了但没发布时的说明，`{ "count", "reason": "translate_budget" | "translate_config" | "translate_failed" | "time" | "images", "message" }`；花园按 `reason` 显示本地化的一句（如“今日翻译额度已用完”）。
- `items[]` 按 `published_at`（没有时 `fetched_at`）从新到旧，至多 100 条。标题和摘要是译文；`image` 是列表用的小图在桶里的 key（没有配图是 `null`；读取接口给花园时改写成相对的 `img/<sha256>.<ext>`）。列表只放索引，不放整个 FeedObject。
- `type`：`article`，或记录的类型（`product`、`order`、`event`、`email`）。`act` 同 FeedObject 的 `act`（§3.4）：文章第一版是 `added`，更正后是 `changed`。
- 记录的条目另有 `record`（记录文件的 `<record>`）和 `section`，`id` 是链的 id（`<section>`、换行、身份键，SHA-256 的前 16 个十六进制字符）：一条链在 `items` 里只留最新的一条，`object_id` 是它最新的 FeedObject；`title`、`summary` 是 FeedObject 的（§3.7），`image` 是记录的小图（`_data/rf/…`，没有是 `null`）。花园只显示 `type` 是 `article` 的条目。
- 作业整份重写这个文件；别的角色不写它。

### 3.3 `_data/a/<article>.json`

```json
{
  "schema": "buckyos.site.article/1",
  "id": "0123456789abcdef", "source": "news-yahoo-co-jp",
  "url": "https://news.yahoo.co.jp/articles/…", "lang": "ja",
  "published_at": 1764000000000, "fetched_at": 1764001700000, "rev": 1,
  "object_id": "cyfeed:…", "object": { "…": "§3.4" },
  "title": { "o": "<原文>", "t": "<译文>" },
  "summary": { "o": "", "t": "<译文摘要>" },
  "byline": "<作者或媒体>",
  "tags": ["科技"],
  "blocks": [
    { "type": "p", "text": { "o": "…", "t": "…" } },
    { "type": "img", "src": "_data/img/<sha256>.jpg", "object": "cyfile:…", "alt": { "o": "…", "t": "…" }, "w": 1280, "h": 720 },
    { "type": "table", "rows": [ [ { "o": "…", "t": "…" } ] ] }
  ],
  "comments": [ { "author": "…", "at": 1764000500000, "text": { "o": "…", "t": "…" } } ],
  "links": [ { "url": "https://…", "text": { "o": "…", "t": "…" }, "article": "fedcba9876543210" } ],
  "images": { "cyfile:…": { "key": "_data/img/<sha256>.jpg", "w": 1280, "h": 720 } },
  "thumb": "_data/img/<sha256>.jpg"
}
```

- `source` 是来源的 id，`site capture` 收进来的是 `_found`（§5.7）。
- 双语文本一律是 `{ "o": 原文, "t": 译文 }`。原文语言和库的语言相同时 `t` 等于 `o`。花园按文本渲染，从不当 HTML 插入。
- `blocks[].type`：`p`、`h2`、`h3`、`quote`、`li`、`code`（都带 `text`）；`img`（`src` 是桶里的 key，`object` 是它的 `cyfile` ID，`alt`、`w`、`h`；图片没取到时 `src`、`object` 为 `null`、带 `"missing": true`）；`table`（`rows` 是双语文本的二维数组）。正文里的链接收在 `links`，不做行内链接；`links[].article` 是这个网址在库里的文章 id（收录了才有）。
- `comments` 至多 `sources[].comments` 条，按原站的默认排序。`author` 是原站显示的名字。
- `rev` 从 1 起；原文更正后覆盖同一个 key，`rev` 加一。
- `thumb`：列表用的小图（长边至多 480）的 key，没有配图是 `null`。
- `object`、`object_id`：FeedObject 外壳（§3.4）。文章 JSON 是完整的一份，外壳是它的一个视图；两者冲突时不为外壳删减文章。
- **库里只用 `<article>` 作主键**：花园的路由、阅读记录都用它，更正不会断开。HomeStation 认的是 ObjId，更正靠 `base_on` 接上（§5.4）。

### 3.4 FeedObject 外壳

每篇文章、每个记录的每一版带一个合法的 FeedObject（按 HomeStation 的私人抓取约定：主人名义、没有 `entry`、只在本地、不签名、不发表），`object_id` 是它的 ObjId（`cyfeed`，规范化 JSON 的 SHA-256）。FeedObject 是 CYFS 标准对象（cyfs-ndn《CYFS 标准对象》§18，冻结为 v1）：字段、`act`、`content.type` 与 `wraps` 的对应、上限以那一章为准；`lib/site/feed.ts` 用 websdk 的 `ndn.feedObjectFromJsonChecked` 校验、算 ObjId，HomeStation 用 `ndn_lib::FeedObject`，是同一份规则。它就是 `capture.put` 送进 HomeStation 的对象（§5.4）。

```json
{ "kind": "post", "publisher": "<spider.json 的 owner_did>", "iat": 1764001700,
  "content": { "type": "article", "title": "<译文标题>", "summary": "<译文摘要>",
               "cover": "cyfile:…", "media": [ { "object": "cyfile:…", "alt": "…" } ] },
  "wraps": "cyfile:…", "tags": ["科技"], "link": "<原文网址>",
  "source": { "kind": "web", "original_url": "<原文网址>", "original_author": "<byline>", "captured_at_ms": 1764001700000,
              "section": "listing" },
  "act": "changed", "base_on": "cyfeed:…" }
```

- `wraps` 是 `_data/md/<article>.md` 的 `cyfile` ID；`cover`（第一张配图）、`media`（至多 9 张，其余只在 `blocks` 里）是 `_data/img/` 里图片的 `cyfile` ID。都取 `PUT /bucket/v1` 返回的 `obj_id`，不在脚本里自己算。没有配图就没有 `cover` 和 `media`。
- `iat` 是抓取时刻（秒，`fetched_at / 1000` 取整），`captured_at_ms` 是 `fetched_at`。不带 `nonce`、`entry`。同一次抓取算出来的 ObjId 是确定的。
- 更正（`rev` 加一）是新的对象，`base_on` 指前一个 `object_id`，`act` 是 `changed`；第一版没有 `base_on`，`act` 是 `added`。文章的 `source.section` 是 `listing`（`_found` 的也是）。记录的外壳见 §3.7。
- `tags` 是文章的 `tags`（至多 3 个，取自 `spider.json` 的 `topics`）；`_found` 的文章后面再接上 `site capture --tags` 给的（§5.7）。合计至多 16 个，每个 1–64 个字符。空数组、空字符串、`null` 的字段都不写进对象。
- 标题和摘要合计超过 8000 字符时摘要截短。对象超过 64 KiB、或校验不过时，这一篇不发布。
- Markdown：`# 标题`，一行 `原文：<网址>`，然后各块按顺序（`p` 是段落，`h2`/`h3` 是 `##`/`###`，`quote` 是 `>`，`li` 是 `-`，`code` 是围栏代码块，`img` 是 `![alt](<图片的 cyfile ID>)`，没取到的图不写，`table` 是 Markdown 表格），只用译文，页面文字里的 Markdown 和 HTML 记号都转义。评论不进 Markdown。
- 原站的评论不做成 FeedObject。原文、原文语言、发布时间在 FeedObject 里没有位置，留在文章里。
- 要登录才能看到的来源照样有外壳；送进 HomeStation 时 `spider.needs` 是 `login`，引用转发和花园的访客怎么对待它由 HomeStation 定。

`lib/site/feed.ts` 在标准对象的校验之外只多查一条：规范化 JSON 至多 64 KiB（上一条）。

### 3.5 事件

事件不在库里。HomeStation Goal 的扫描在对象之间建立关联（同一件事、后续报道……），事件存在 HomeStation（TODO §3.8，HomeStation 协议与实现）。花园经读取接口的 `events.json` 读到只涉及授权给它的来源的那部分，形状见那里。

### 3.6 阅读记录

花园页面上报的一条：`{ "article": "<article>", "source": "<source>", "opened_at": <ms>, "dwell_ms": <整数>, "max_scroll": <0–100 的整数> }`。`dwell_ms` 只算页面可见的时间；`max_scroll` 是读到的最远位置占全文的百分比。

一批上报（花园读取接口的 `POST _read` 的正文，样例 `fixtures/site/read_batch.json`）：

- 正文至多 16 KiB；
- 是 JSON 数组，1 到 50 条，每条恰好是上面五个字段：`article` 是 16 个小写十六进制字符，`source` 是 `<source>`（§1），`opened_at`、`dwell_ms` 是非负整数，`max_scroll` 是 0 到 100 的整数。不是这样的（缺字段、多字段、类型不对、不是数组、空数组）整批拒收。
- 只收主人的会话。HomeStation 把正文原样写成 `_read/<yyyymmdd>/<ulid>.json`（UTC 日期；`<ulid>` 是 26 个字符的大写 Crockford base32，按时间排序），带 90 天的过期时间。其余的校验和回应（会话、`Origin`、频率）见 HomeStation 协议与实现。

`_data/reading.json`（汇总，保留 90 天内的记录）：

```json
{ "schema": "buckyos.site.reading/1", "updated_at": 1764000000000, "since": 1756000000000,
  "articles": { "<article>": { "source": "…", "opens": 2, "dwell_ms": 84000, "max_scroll": 100, "last_opened_at": 1764000000000 } },
  "sources": { "<source>": { "opens": 12, "dwell_ms": 600000, "last_opened_at": 1764000000000 } },
  "tags": { "科技": { "opens": 7, "dwell_ms": 420000 } } }
```

阅读记录只给维护这个库的 Agent 用；主人在 App 里可以看、清除（删掉 `_read/` 和 `reading.json`）和关闭。

### 3.7 记录

来源交回的 `records`（§4.2）由流水线做成记录：一样东西一个记录文件，它在每个来源的每一处是一条链，每条链有自己的 FeedObject 版本序列。程序在 `lib/site/records.ts`。

**记录文件** `_data/r/<type>/<record>.json`：

```json
{ "schema": "buckyos.site.record/1", "type": "product", "key": "prod:shop.example/CP.MA.00000735.01",
  "chains": { "shop-example/cart": { "feed_id": "cyfeed:…", "object_id": "cyprod:…", "first_seen_at": 1796000000000,
                                     "last_seen_at": 1796300000000, "removed": false } },
  "object": { "…": "最新的一版名词" }, "object_id": "cyprod:…",
  "history": [ { "at": 1796300000000, "source": "shop-example", "section": "cart", "act": "changed", "via": "jsonld",
                 "feed_id": "cyfeed:…", "object_id": "cyprod:…", "object": { "…": "这一版" }, "feed": { "…": "这一版的 FeedObject" } } ],
  "files": { "https://shop.example/img/mini4.jpg": { "key": "_data/rf/product/<record>/<sha16>.jpg", "object": "cyfile:…",
                                                      "thumb": "_data/rf/product/<record>/<sha16>.jpg" } } }
```

- `key` 是名词的身份键（`ndn.recordKey`）：商品 `prod:<site>/<site_id>`（没有站内编号时 `prod:<url>`），订单 `order:<site>/<order_id>`，活动 `event:<uid>`（重复活动的一次是 `#<recurrence_id>`），邮件 `mail:<message_id>`（没有时用原文的 ObjId，再没有用发件人、时间和主题）。`chains` 的键是 `<来源>/<section>`。
- `history` 至多 200 版，超了去掉最旧的；价格曲线、改期记录从这里读。`files` 是为它存下的文件，按来处（图片的网址、`raw`、`html`、`doc:<网址>`……），下一次同样的来处直接用，不再取。
- 名词对象不单独写成桶里的 key（桶只收文件，§2）：它随附在 `capture.put` 里给 HomeStation（§5.4），其他读的人读记录文件。
- 作业另在 `data/records.json` 记这个来源的链（链 id → `type`、`record`、`section`、`last_seen_at`、`removed`，活动另有 `starts`、`ends`），判断 `removed` 和清理按它做。

**`act`。**

- 名词先过标准对象的校验（`ndn.recordObjectFromJsonChecked`），不合法的这一条不发（记在结果的 `rejected`）。图片、长正文（活动介绍，`body_blocks` 写成 Markdown）、邮件原文和附件、订单的单据先写进 `_data/rf/`，`cyfile` 填进名词再算 ObjId。
- 链不存在或已经 `removed`：`added`。名词的 ObjId 变了：`changed`。没变：不发 FeedObject，只改 `last_seen_at`。来源明说没有了（`gone`）：`removed`。
- `removed` 只在 `sections` 写明这一处这一次完整列出时判断：这一处的链这一次没出现的是 `removed`。判断的只有 `page`、`cart`、`wishlist`、`calendar`、`listing`；`search`、`orders`、`inbox`、`sent` 从不判断。`calendar` 带 `window`（`YYYY-MM-DD`）时只判断开始日期落在窗里的。
- **版本爆炸的保护**（§5.3）：已有的链至少 4 条、这一次一半以上是 `changed`、差异全在同一个字段时，这一批不发布，按 `program` 失败，说明里写着是哪个字段（多半是漏排除了一个易变字段：浏览次数、库存计数……）。

**记录的 FeedObject。** `content.type` 是 `product`、`order`、`event`、`email`，`wraps` 是名词的 ObjId，`content.title`、`content.summary` 按 `act` 和差异由模板生成（库的语言；`en`、`zh`、`ja` 有模板，别的语言用 `en`），不调模型：

```json
{ "kind": "post", "publisher": "<owner_did>", "iat": 1796300000,
  "content": { "type": "product", "title": "DJI Mini 4 Pro", "summary": "$759.00 → $699.00", "cover": "cyfile:…" },
  "wraps": "cyprod:…", "link": "https://shop.example/p/mini-4-pro",
  "source": { "kind": "web", "original_url": "https://shop.example/p/mini-4-pro", "name": "Shop Example",
              "captured_at_ms": 1796300000000, "section": "cart" },
  "act": "changed", "base_on": "cyfeed:…" }
```

- `base_on` 是这条链上一版的 FeedObject（`removed` 之后又出现的 `added` 接在 `removed` 那一版上）；链的第一版没有。`cover` 是名词的第一张图（订单取第一件商品的图）。`link` 是名词的 `url`，没有时不写，`original_url` 用来源的 `home_url`。
- 摘要举例：新商品是价格，降价是 `$759.00 → $699.00`，购物车里拿掉是 `Removed from the cart`；活动改期是 `Moved to Dec 13, 2026, 10:00 AM`，取消是 `Cancelled`；订单是状态和承运人（`Delivered · UPS`）；邮件是发件人。

**送不送 HomeStation（Q7）。** 商品、活动的 FeedObject 送（§5.4，带 `wrapped`）；订单、邮件只留在库里，不送。

**保留。** 一条链最后一次看到（`removed` 也算一次看到）之后：商品 180 天，订单 730 天，邮件 365 天；活动是结束那天之后 365 天。每天的清理（§5.1 第 7 步）问 `capture.held`：HomeStation 还 hold 着这条链的哪一版 FeedObject，这条链就留着；一个记录剩最后一条链时，它的名词对象或文件还被别的卡片显示着，也留着；不 hold 的，链从记录文件里去掉、`history` 里它的那些版本一起去掉；一个记录没有链了，连同 `_data/rf/<type>/<record>/` 一起删。

**花园。** 产出订单、邮件、主人日历（`section` 是 `calendar` 的活动）的来源不能授权给花园：`site garden grant` 拒绝，这几类等它们的产品单另定。

## 4. 来源包

一个目录：

| 文件 | 内容 |
| --- | --- |
| `source.json` | 声明（下面） |
| `extract.ts` | 取数的程序，默认导出一个函数（§4.2） |
| `fixtures/` | 几份真实页面，给 `site try --fixtures` 和以后修它的人用；`fixtures/index.json` 是 `{ "<网址>": "<文件名>" }`，`site try --record` 把取到的页面和它一起写下。`fixtures/browser/<16 位十六进制>.json` 是 `ctx.browser` 的答复（`{ schema: "buckyos.site.browser/1", script, url, args, data }`，文件名是脚本、网址、参数的散列），`fixtures/read/` 是 `ctx.read` 的答复，`--record` 写、`--fixtures` 读；`fixtures/variants/` 放改过的页面（降价、取消、拿出购物车），给测试用 |
| `NOTES.md` | 怎么取、怎么核对、有什么坑；给以后修它的 Goal 和 Work 看 |

至多 200 个文件、20 MiB（它整个装进一个 Goal 作业）。

### 4.1 `source.json`

```json
{ "schema": "buckyos.site.source/1", "id": "news-yahoo-co-jp", "title": "雅虎日本",
  "home_url": "https://news.yahoo.co.jp/", "match": [ { "host": "news.yahoo.co.jp" } ],
  "lang": "ja", "kind": "news", "needs": "http",
  "every_secs": 1800, "max_new": 20, "keep_days": 30, "comments": 10,
  "check": { "min_chars": 200, "median_ratio": 0.3, "max_replacement": 0.01 } }
```

- `needs`：`http`（普通请求，不开浏览器）、`browser`（要渲染，用后台标签页）、`login`（要主人的登录态，用后台标签页）。取数的顺序是订阅源 / 接口 → 普通请求 → 浏览器，能用前面的不用后面的。
- `check` 是核对的阈值，都可以省略（§5.3）。
- `site source put` 把 `id`、`title`、`home_url`、`match`、`lang`、`kind`、`needs` 和四个参数写进 `spider.json` 的这一项；主人后来在 `spider.json` 里改的 `every_secs`、`max_new`、`keep_days`、`comments`、`title` 以 `spider.json` 为准，重新 `put` 不覆盖。

### 4.2 `extract.ts`

```ts
export default async function extract(ctx: ExtractCtx): Promise<Extracted>;

interface ExtractCtx {
  source: SourceDef;                 // source.json；every_secs、max_new、keep_days、comments 是 spider.json 里这一项的现值
  state: unknown;                    // 上次返回的 state（第一次是 null）
  limit: number;                     // 这一次最多取多少篇新文章
  known(url: string): boolean;       // 这个网址已经收录、而且不需要重取
  log(message: string): void;
  fetch(url: string, init?: { conditional?: boolean; headers?: Record<string, string> }):
    Promise<{ status: number; url: string; text: string; notModified: boolean; headers: Headers }>;
  html(text: string): Document;      // linkedom
  xml(text: string): Document;       // linkedom
  feed(text: string): FeedEntry[];   // RSS 1.0 / 2.0、Atom：{ url, title, published_at?, summary?, image?, content_html?, comments_url? }
  blocks(root: Element, base: string): { blocks: RawBlock[]; links: RawLink[] };   // 把正文的 DOM 变成块
  browser<T>(url: string | null, script: string, args?: unknown): Promise<T>;       // 仅 needs 为 browser / login
  jsonld(doc: Document, base?: string): RecordDraft[];   // 页面 JSON-LD 里的 schema.org Product / Offer / Event
  ics(text: string): RecordDraft[];                       // iCalendar 文件里的 VEVENT
  mail(raw: string): Promise<RecordDraft>;                // 一封邮件的原文（RFC 5322）
  read(type: RecordType, root: Element | string): Promise<RecordDraft>;   // 模型读一样东西
}

interface Extracted {
  list: { url: string; title: string; published_at?: number; summary?: string; image?: string }[];
  items: RawArticle[];
  state?: unknown;
  records?: RawRecord[];             // 这一次看到的东西（§3.7）
  sections?: SectionSeen[];          // 这一次完整列出的地方：判断 removed 用
}

interface RawRecord {
  type: "product" | "order" | "event" | "email";
  section: "page" | "search" | "cart" | "wishlist" | "orders" | "calendar" | "listing" | "inbox" | "sent";
  data: object;                      // 名词的 JSON（cyprod / cyorder / cyevent / cymail），钱是最小单位的整数
  images?: string[];                 // 图片的网址：存成 cyfile 后填进 data.images（订单填进 items[].image，取 items 里的网址）
  body_blocks?: RawBlock[];          // 长正文（活动介绍），同文章的块：存成 Markdown 后填进 data.body
  raw?: string;                      // 邮件原文：存成 .eml，HTML 和附件另存，填进 data
  documents?: { kind: string; url?: string; content_base64?: string; number?: string; issued_on?: string; name?: string; mime?: string }[];
                                     // 订单的发票、收据：url 由流水线取，或者脚本直接给字节
  gone?: boolean;                    // 来源明说没有了（404、下架、显示已删除）
  via?: "jsonld" | "ics" | "mime" | "dom" | "model";   // 辅助函数填好；自己从 DOM 拼的不写，算 dom
}
type RecordDraft = Omit<RawRecord, "section">;
interface SectionSeen { section: string; complete: true; window?: { from: string; to: string } }   // 日历的时间窗，YYYY-MM-DD

interface RawArticle {
  url: string; title: string; lang?: string; published_at?: number; byline?: string; summary?: string;
  blocks: RawBlock[];                // { type: "p" | "h2" | "h3" | "quote" | "li" | "code", text } |
                                     // { type: "img", url, alt? } | { type: "table", rows: string[][] }
  comments?: { author?: string; at?: number; text: string }[];
  links?: RawLink[];                 // { url, text }
}

// 失败：throw new SiteError("auth" | "transient" | "program", message)
// SiteError 是运行环境给的全局名字，不用 import；抛出的错误带 kind 字段（"auth" | "transient"）也认，别的都算 program
```

- `ctx.fetch`：统一的 UA，同一主机每秒至多 1 次，跟随重定向，30 秒超时。`conditional: true` 时带上次的 `ETag` / `Last-Modified`，回 304 时 `notModified` 是真、`text` 为空。`401`、`403` 不抛错，由 `extract` 决定是不是 `auth`。网络错误和 5xx 抛 `transient`。
- `ctx.browser(url, script, args)`：经 `browser.background_run`（Agent Browser Protocol §7.1）在后台标签页里跑包里的 `script`（相对来源包的路径，`.mjs`）；`url` 给了就先打开它。`needs` 是 `http` 的来源调它抛 `program`。失败怎么算：脚本抛的错带 `code: "auth"`（任务的错误以 `auth: ` 开头）是 `auth`；浏览器不可用、Agent Service 连不上、站点连不上（`net::ERR_…`、`page.goto` 超时）、整次任务超时是 `transient`；其余（脚本抛错、等页面上的某样东西没等到）是 `program`。
- `list` 是这一次看到的列表（已收录的也在内），用来判断“列表原来有、现在空”；`items` 是这一次取下来的新文章，至多 `limit` 篇。一个来源没有变化时两者都可以是空的，前提是这一次用条件请求确认过没变（返回 `state` 里记着）。
- `extract.ts` 只能 import 包里的相对路径；解析一律用 `ctx.html`、`ctx.xml`、`ctx.feed`、`ctx.blocks`、`ctx.jsonld`、`ctx.ics`、`ctx.mail`，不自己 import 解析库。
- `records`：名词的校验和 `act` 见 §3.7。只取主人能看到的、页面上原本就有的；`data` 不写抓取时刻、浏览次数这类每次都变的字段（§5.3 的保护会拦下来）。访问凭据不进任何记录：私密日历地址这类东西只存在 `state` 里。
- `ctx.jsonld(doc, base)`：取顶层、数组、`@graph`、`mainEntity`、`itemListElement` 里的节点，映射成商品（价格、原价、库存、评分、GTIN 补成 14 位……）或活动（时间带时区、地点、主办、票价、状态）。`ctx.ics(text)`：每个 `VEVENT` 一条，时区按 `TZID`（不是 IANA 名字的算浮动时间），全天的给 `start_date` / `end_date`，重复规则原样放在 `rrule`，单次改动带 `recurrence_id`。`ctx.mail(raw)`：解析头和正文，`raw` 留着给流水线存原文、HTML、附件；HTML 里的远程图片从不去取。
- `ctx.read(type, root)`：把页面的一块（元素或文字，元素先变成带链接和图片地址的纯文本）交给模型，按名词的 JSON Schema 读成一条；一次读一样东西，列表页先由 DOM 规则切成条再逐条读。走 §5.2 的那条模型调用，用 `limits.model_tokens_per_day`，额度用完抛 `budget`（这一次的记录都不发布，结果行 `kind` 是 `budget`，第二天继续），没有模型抛 `config`。读回来的照样过名词的校验。答复按读的文字缓存在包的 `state` 里是包自己的事；`site try --fixtures` 用 `fixtures/read/` 里的。
- `state` 至多 64 KiB，存在作业的 `data/` 里。

## 5. `site` 命令

`src/tools/buckyos-agent/commands/site.ts`。输出：stdout 一行 AgentToolResult；退出码 0 完成，1 参数或包不合法，2 服务拒绝或失败，4 超时，5 本地文件错误。**作为 Goal 作业运行时（环境里有 `OPENDAN_JOB_RUN_ID`）`site sync`、`site reading --compact`、`site things`、`site hs-sources` 的 stdout 最后一行改为作业的结果行** `{ "summary", "kind"?, "metrics" }`（Agent State Protocol §9.9）。

| 子命令 | 作用 |
| --- | --- |
| `site init [--language ..] [--topics a,b,c] [--owner-did <did>]` | 没有 `spider.json` 就建（`gardens` 是空的）。已有时什么都不改，打印现状。`owner_did` 取 control-panel 的 `owner.context`，取不到时要 `--owner-did`。不装模板，也不授权：桶是 HomeStation 的 |
| `site status [--json]` | 每个来源的显示状态和最近同步、各花园的授权、开着的升级请求 |
| `site match <网址>` | 已收录的文章（id、ObjId）、属于哪个来源、还是都不是 |
| `site config get [<路径>]`、`site config set <路径> <JSON 值>` | 读写 `spider.json` 的一个字段（`language`、`topics`、`sources.<id>.<字段>`、`reading.enabled`、`limits.*`、`maintainer`；`gardens` 用 `site garden`），带 `If-Match`，冲突时重读再改，三次不成报错 |
| `site source put <dir> [--state preparing\|active\|failed] [--note ..] [--for ..] [--goal <goal_id>]` | 校验来源包，写 `_src/<source>/<新版本>/`，更新 `spider.json` 里这一项。新加的一项记 `added_by`（给了 `--goal` 或环境里有 `OPENDAN_GOAL_ID` 时是 `goal:<goal_id>`）；`--for` 写 `added_for`（§3.1）；`--note` 是失败的原因 |
| `site source list`、`site source get <id> <dir>`、`site source rm <id>` | 列出（含 `added_by`、`added_for`、`note`）；把桶里当前版本取到空目录；从 `spider.json` 和各花园的授权里去掉这一项，删 `_src/<id>/`、`feed/<id>.json`（删不掉的改成立刻过期；文章按保留期清理） |
| `site garden grant <AppInstanceId> --sources a,b [--login] [--title ..]` | 写 `gardens` 里这一项：`sources`、`login` 整个替换，`title` 不给时留原来的、没有就取 AppId 的第一段，`granted_at`、`granted_by` 是这一次。App 也可以写成 AppId（补上 `@<主人的用户名>`）、AppDID（`did:bns:garden-news.alice`）或名字（`garden-news`：`owner_did` 是 `did:bns:<x>` 时补成 `garden-news.<x>.bns.did@<用户名>`，否则报错，要写全）；别的用户的 App 不收。来源必须在 `sources[]` 里，产出订单、邮件、主人日历的来源不行（§3.7），至多 32 个花园。带 `If-Match`，冲突时重读再改。只在主人要求时用 |
| `site garden revoke <AppInstanceId>`、`site garden ls` | 删掉这一项，花园什么都读不到了；列出各花园的授权 |
| `site try <dir> [--limit 3] [--no-translate] [--fixtures] [--record] [--out <dir>]` | 跑取数、核对、（翻译），结果按桶的布局写到本地目录（另有一份只有这个来源的 `_data/spider.json`），打印核对结论；不写桶，不送 HomeStation。`--fixtures` 只从包里的 `fixtures/` 取页面，`ctx.browser`、`ctx.read` 用 `fixtures/browser/`、`fixtures/read/` 里存的答复（没存的抛 `program`）；`--record` 把这一次取到的页面和这两样的答复存进 `fixtures/`。取不到的图片当场按 `missing` 处理。记录照样做（§3.7），结果里有 `records` |
| `site sync <source> [--dir <来源包>] [--time-limit <秒>] [--no-translate]` | 完整跑一遍（§5.1）。不给 `--dir` 时从桶里取当前版本 |
| `site capture <网址> [--file <保存的页面>] [--tags a,b] [--no-translate]` | 把来源以外的一个公开网页收成 `_found` 的文章并送进 HomeStation（§5.7）；商品页、活动页收成记录 |
| `site things [--days 7]` | 主人在这个 Agent 的浏览器里看过的商品和活动（`browser.things`）收成 `_found` 的记录（§5.8）。连不上 Agent Service 时回 `no_browser` |
| `site preview <花园目录> [--data <dir>] [--port <n>]` | 在本机起服务看一个花园：`/` 是 `<花园目录>/web/`，`/home/<user>/garden/<app>/` 按 HomeStation 读取接口的形状给数据，取自 `--data`（`site try` 的输出）或真实的桶（只给 `garden.json` 栏目用到的来源）。程序在 `lib/site/preview.ts`（TODO §3.12 K13） |
| `site upgrade open <id> --title .. --summary .. --file <路径> [--source <id>] [--goal <goal_id>]`、`site upgrade close <id>`、`site upgrade dismiss <id>`、`site upgrade list` | 升级请求（§3.1）。`goal_id` 取 `--goal`，没给时取环境里的 `OPENDAN_GOAL_ID`，再没有取 `maintainer.goal_id`。`close` 是升级做完了（`closed`），并撤回 Goal 为这条请求发的通知（原因 `resolved`；撤不掉不影响关闭，结果写在 summary 里）；`dismiss` 是主人说了不做（`dismissed`，和 App 里点“暂不”写的是同一个状态），都记 `decided_at` |
| `site reading [--days 7] [--json]`、`site reading --compact` | 阅读汇总；`--compact` 把 `_read/` 汇成 `reading.json`（汇总作业跑它）。同一次打开（`article` 和 `opened_at` 相同）的几条记录只算一次打开，停留相加。作业结果行的 `metrics`：`{ records, opens_7d, dwell_ms_7d, articles_7d, profile }`，`profile` 是最近 7 天按停留排的前 3 个标签和前 3 个来源（`tags:科技,经济;sources:news-yahoo-co-jp`），检查脚本拿它判断阅读有没有明显变化 |
| `site visits [--days 7] [--json]` | 主人在这个 Agent 的浏览器里看过什么（`browser.visits`，Agent Browser Protocol §7.3）：按主机、按页面（去掉查询串的网址、标题）列出次数、停留和最近一次；主人把记录关掉了会写明。它问的是这个 Agent 自己的 Agent Service（`OPENDAN_BROWSER_RPC`），这个运行环境连不上时回 `no_browser`；不读写桶 |
| `site hs-sources [--json]` | 主人的 HomeStation 自己抓取的来源和其中出问题的（§5.5）；不读写桶 |
| `site rules ls [--list feed\|th-<id>] [--json]`、`site rules put <file\|->`、`site rules test <file\|->`、`site rules rm <id>`、`site rules feed <source>` | 主人 HomeStation 的筛选规则（§5.6）；不读写桶 |

二期的 `site template *`、`site events *`、`site supplement put` 没有了：模板进了花园 App 的工程，事件来自 HomeStation 的关联，一次性的材料由 `site capture` 收进 HomeStation 的 Inbox。

Spider 维护 Goal 的作业：

- 来源：`agent-session goal job put src-<source> --goal <goal_id> --dir <来源包> --command "site sync <source> --dir {dir}" --every <every_secs> --timeout 600`。
- 汇总：`… job put site-reading --dir <目录> --command "site reading --compact" --every 3600`。
- HomeStation 的来源：`… job put hs-sources --dir <目录> --command "site hs-sources" --every 1800`。
- 看过的商品和活动：`… job put site-things --dir <目录> --command "site things" --every 3600`。
- 后三个的 `<目录>` 里要有一个文件（比如一份写明这个作业做什么的 README）：空目录装不成作业。

只读权限的 Agent 写不进桶，不能维护这个库：写操作回 `permission_denied`，说明里请它把做好的东西留在工作目录并报告。

### 5.1 `site sync` 的步骤

| 步骤 | 做法 |
| --- | --- |
| 0 补送 | 上一次 HomeStation 没收下的先送（§5.4） |
| 1 取数 | 跑 `extract.ts`（§4.2）。`ctx.read` 遇到额度用完（`budget`）或没有模型（`config`）时这一次什么都不发布，结果行 `ok`、`kind` 是 `budget`（`config` 另记进 `status.error`），第二天继续 |
| 2 核对 | §5.3。单篇不过就不发这一篇；一次里超过一半不过，整批失败（`program`）。核对过了再做记录（§3.7）：存文件、校验名词、定 `act`、写记录文件；版本爆炸时整批失败（`program`） |
| 3 图片 | 下载（带 `Referer`，单张至多 8 MiB），有 `magick` 时缩到长边 1280、去元数据、另出长边 480 的小图；没有 `magick` 时存原图（至多 2 MiB，小图用同一张）。取不到的（网络错误、超时、4xx / 5xx）留到下次，同一张连续两次取不到按 `missing` 发布。取到了但不是库里收的图片（SVG、ICO、BMP、回 200 的错误页等，认不出是 JPEG / PNG / GIF / WebP / AVIF 的）当场去掉这一块，不重试、不留占位，文章照常在这一次发布；地址以 `.svg` 结尾的不去取（`ctx.blocks` 也不把它和 `data:` 图片变成块）。取到了、是图片但存不下的（超过大小上限、转换失败）当场按 `missing` 发布 |
| 4 翻译与归类 | §5.2 |
| 5 封装与写入 | 图片、Markdown 先写，拿到 `cyfile`；组 FeedObject、校验、算 ObjId；写文章；每发布 10 篇和结束时重写 `feed` |
| 6 送进 HomeStation | 每写完一篇就 `capture.put`（§5.4） |
| 7 清理 | 每天一次：过保留期、HomeStation 不再 hold、图片也不再显示的文章（连同它的 Markdown）和没有文章引用的图片，一次至多删 500 个（§5.4）；过了保留期的链（§3.7），一次至多问 500 条 |
| 8 记录 | 结果行：`{ summary, kind?, metrics: { listed, new, published, rejected, images, tokens, ms, pending, pending_reason, hs_sent, hs_pending, records, read_tokens } }`。`records` 是这一次写的 `act` 数（记录的 FeedObject 条数），`read_tokens` 是 `ctx.read` 用掉的 token（算在 `tokens` 里），检查脚本据此看出哪个来源最费 token、该不该换成结构化的路。`pending` 是取到了还没发布的篇数，`pending_reason` 是 `null` 或 `feed` 里 `pending.reason` 的值（§3.2）；`hs_sent`、`hs_pending` 见 §5.4。宿主不保留退出码为 0 的运行的 `kind`，检查脚本靠这几项知道翻译被拒、图片在等、HomeStation 没收 |

- 续跑：没发布完的文章（取到了、还没翻译或还没取完图）记在作业的 `data/pending.json`，下一次先做它们。`--time-limit` 缺省 480 秒：到时不再开始新的一篇，已发布的已经可见。
- 作业的 `data/`（不作为作业运行时是当前目录的 `.site-job/<source>/`）：`state.json`（`extract` 的 `state`、条件请求的 `ETag` / `Last-Modified`、最近 30 篇的正文长度、一天内核对没过的网址）、`pending.json`、`index.json`（这个作业发布过的文章、它们当前版本的 ObjId 和图片，第 7 步的清理按它做）、`unlisted.json`（写了文章、还没写进 `feed` 的条目）、`hs_pending.json`（§5.4）、`tr/<article>.json`（译文缓存）、`records.json`（这个来源的链，§3.7）。
- `pending.reason` 的取法：翻译被预算或配置拒绝是 `translate_budget` / `translate_config`；图片等下一次重试是 `images`；译文长度对不上、模型临时出错是 `translate_failed`；时间到了是 `time`。`message` 写明原因。一篇文章的翻译连续三次同步都失败就放弃它。
- 状态怎么变：通过核对 → `ok`，更新 `checked_at`；`auth` → `needs_login`（带 `login_url`，缺省是 `home_url`）；`program` → `failed`；`transient` → 状态不变、只记 `error`（宿主会重试）。失败时旧的 `items` 原样保留。
- 作业不暂停自己：`needs_login`、`failed` 的来源照时间表再试，主人登录后或原站恢复后自动回到 `ok`。
- 退出码：通过核对是 0（翻译或 `ctx.read` 被拒、HomeStation 没收时也是 0，被拒时结果行的 `kind` 是 `budget`）；其余非 0，`kind` 是 `auth`、`program` 或 `transient`。

### 5.2 翻译与归类

- 一篇一次请求：标题、摘要、各块、评论、链接文字的原文数组进去，等长的译文数组出来，用 `json_schema` 约束；同一次请求给出至多 3 个 `topics` 里的标签，原文没有摘要时补一条。数组长度对不上重试一次，再不行这一篇留到下次。不在 `topics` 里的标签丢掉。
- AICC `helper.llm_chat`，模型 `llm.translate`，`policy: { no_fallback: true }`。没有可用模型、额度、权限的拒绝是配置问题（`pending.reason = translate_config`），不重试，等下一次同步。
- 原文语言和库的语言相同时不译，只归类和补摘要。
- 按原文块的 SHA-256 缓存在作业的 `data/tr/`，更正文章时只译变了的块。
- 用量：每次调用往 `OPENDAN_USAGE_LOG` 追加一行 `{ at_ms, model, run_id, input_tokens, output_tokens, total_tokens }`（和 `xllm` 同一格式，`run_id` 是 `OPENDAN_JOB_RUN_ID`）。没有这个变量时（Work 里试跑）不记。
- 预算：本次运行已用的 token 达到 `OPENDAN_MODEL_BUDGET`，或这个 Goal 的作业当天（取 UTC）在 `OPENDAN_USAGE_LOG` 里的用量达到 `limits.model_tokens_per_day` 时，不再翻译：没译的文章不发布（`pending.reason = translate_budget`），第二天继续。`ctx.read` 用同一个额度和同一份用量记录（§4.2）。

### 5.3 核对

| 规则 | 缺省 | 不过时 |
| --- | --- | --- |
| 列表原来有、现在空（没有 304） | — | 整批失败 |
| 标题为空 | — | 这一篇不发 |
| 正文（文本块的原文合计）少于 `max(min_chars, 最近 30 篇的中位数 × median_ratio)` | 200、0.3 | 这一篇不发 |
| 替换字符（U+FFFD）多于正文的 `max_replacement` | 0.01 | 这一篇不发 |
| 3 篇以上正文完全相同 | — | 这几篇都不发 |
| 一次里超过一半不过（至少 2 篇） | — | 整批失败（`program`） |
| 记录：已有的链至少 4 条，一半以上 `changed`，差异全在同一个字段（§3.7） | — | 整批失败（`program`），说明里写着那个字段 |

最近 30 篇的正文长度记在作业的 `data/state.json`。

### 5.4 送进 HomeStation

**什么时候送。** 每写完一篇文章（新的，或更正后的新版本）就调主人 HomeStation 的 `capture.put`：kRPC `/kapi/homestation`，用作业的会话，参数带 `home: <主人的用户名>`（Agent 调用的鉴权见 HomeStation 协议与实现）。

```json
{ "home": "alice",
  "object": { "…": "§3.4 的外壳" },
  "spider": { "source": "news-yahoo-co-jp", "source_title": "雅虎日本", "needs": "http",
              "article": "7eec8758d56a244a", "url": "<规范化网址>" } }
```

- 结果是 `{ obj_id, state: "new" | "exists" | "replaced", replaced }`。只进 Inbox，不指定列表；去哪个待读列表由 HomeStation 的规则定。
- 记录：商品、活动的每个 `act` 都送（订单、邮件不送，§3.7），参数多一项 `wrapped: { obj_type: "cyprod" | "cyevent", object: <名词> }`，HomeStation 校验它的 ObjId 等于 `wraps` 后存进自己的对象表；`spider.article` 是链的 id。
- 原文没变、没有重写的文章不再送。同一个 ObjId 再送一次 HomeStation 什么都不做，所以重跑不怕重复。
- `site try` 不送。

**送不到不影响同步。**

- HomeStation 连不上（一次调用 30 秒没有回答也算）、回 `forbidden`（比如只读的 Agent）、`unavailable` 或别的错误时，这一篇记进作业的 `data/hs_pending.json`：`{ "items": [ { "article", "object_id", "record"? } ] }`（记录带 `{ type, id, section }`，补送时从记录文件的 `history` 取那一版的 FeedObject 和名词），至多 1000 条，超出去掉最旧的。这一次运行里后面的也不再试，直接记进去。
- 下一次同步**先补送**它们（§5.1 第 0 步）。文章已经被更正（`object_id` 不是现在的）或已经被清理掉的不送；等着的时候被更正了，等着的就换成新版本。
- HomeStation 回 `bad_request`（这个对象它不收）时记一行日志、不再送，不挡后面的。
- 结果行的 `metrics`：`hs_sent` 是这一次 HomeStation 收下的篇数（含补送）；`hs_pending` 是运行结束时还在 `hs_pending.json` 里的篇数。检查脚本看到 `hs_pending` 长期不为 0 时提示。

**清理时避开 HomeStation 还 hold 着的。**

- §5.1 第 7 步先问 `capture.held { home, obj_ids }`：`obj_ids` 是过了保留期的文章当前版本的 ObjId，至多 500 个，按抓取时间从旧到新。结果 `{ held: [ObjId] }`：还在某个待读列表里，或者被收藏、稍后读、点赞的，以及它们显示的对象。
- 剩下的再按图片问一遍：把每篇的图片在桶里绑定的 ObjId 拿去问，有一张 held，这一篇就整个留着（文章、Markdown 和全部图片）。由文章做出来的图片卡是另一个 FeedObject，用的是同一张图，只问文章的 ObjId 问不出来（#933）。卡片从列表里移除后，下一次清理照常删。
- held 的这一天不删，第二天再问。问不到（HomeStation 连不上）时这一天的清理推迟到下一次同步。
- 桶的过期时间（§2）仍是兜底：一篇 held 了 181 天以上的文章照样被桶删掉。
- 删除失败（Agent 没有删除权）时把这个 key 重新绑定一次，过期时间设成现在，由桶收走；别的删除错误记一行日志，等过期。都不算同步失败。`site source rm`、`site source put` 删旧版本时也一样。

### 5.5 HomeStation 的来源（`site hs-sources`）

- 经 `sources.list { home }` 读主人 HomeStation 自己抓取的来源：`kind` 是 `rss` 或 `website` 的。关注的人（`person`）不在内。
- **失败中**：有 `lastError`，没有暂停。`error` 取 `lastError.reason`。
- `since` 是从哪一刻起一直失败：
  - 成功过的取 `lastSuccessAt`。最后一次成功之后的第一次失败在它之后的一个抓取周期内，`sources.list` 没给这一刻，所以按最后一次成功算；
  - 没成功过的取来源的建立时间（`sources.list` 给出 `createdAt` 时），否则是这个作业第一次看到它失败的时间，记在作业的 `data/hs_sources.json`（不作为作业运行时是当前目录的 `.site-job/_hs-sources/`）。
- 结果行的 `metrics`：`{ sources, failing_6h, failing_3d, failing: [ { id, title, kind, since, error } ] }`。`sources` 是这类来源的个数；`failing_6h`、`failing_3d` 是失败超过 6 小时、3 天的个数；`failing` 只列失败超过 6 小时的，至多 20 个，失败最久的在前。
- 它不发通知、不唤醒 Goal：Spider 维护 Goal 的检查脚本据此给用户发通知、长期失败时唤醒 Goal（TODO §3.10）。

### 5.6 HomeStation 的筛选规则（`site rules`）

规则决定 Inbox 里的对象进哪个待读列表：`feed` 是默认 Feed，`th-<id>` 是一个 AI Thread（形状和语义见 TODO §3.12 K6、HomeStation 协议与实现）。`site rules` 只是把 kRPC 转给主人的 HomeStation，和 `capture.put` 一样用这个运行环境的会话、带 `home: <主人的用户名>`：

| 子命令 | 调用 | 输出 |
| --- | --- | --- |
| `site rules ls [--list <list>]` | `rules.list { home, list? }` → `{ rules }` | 每条一行：id、列表、非空的条件、`scan`、`by` 和 `rev` |
| `site rules put <file\|->` | `rules.put { home, rule }` → `{ rule, backfilled }` | 存下的规则，和这一次回填收进列表的条数 |
| `site rules test <file\|->` | `rules.test { home, rule }` → `{ hits: [ { obj_id, title, source, why, pending? } ], total, need_scan }` | 现在会命中的条目（至多 50 条）、总数、还要扫描的条数；不写任何东西 |
| `site rules rm <id>` | `rules.delete { home, id }` → `{ ok }` | 已经收进列表的条目不动 |
| `site rules feed <source>` | 先 `rules.list { list: "feed" }`，没有就 `rules.put` | 让这个来源的对象都进默认 Feed |

- `put`、`test` 的规则是一个 JSON 对象（文件，`-` 是 stdin）：`{ id?, list, when: { sources?, publishers?, tags_all?, tags_any?, keywords_any?, exclude_keywords?, within_days? }, scan?: { criterion } }`。没有 `id` 是新的一条；写进去的 `by` 总是 `agent`（文件里的 `by` 不算）。规则先在本地读，不是 JSON 对象的回退出码 1，不调 HomeStation。
- HomeStation 校验规则：没有 `list`、`when` 的条件全空（`homestation.rules.emptyWhen`）等都回它的错误，退出码 2。
- `site rules feed <source>` 写的是 `{ list: "feed", when: { sources: [<source>] }, by: "agent" }`。已经有一条 `feed` 的规则不带 `scan`、`when` 里除了 `sources` 没有别的条件、`sources` 里有这个来源时，什么都不写（`within_days` 不看）。加推荐来源、主人要在首页看到时 Work 用它（TODO §3.11）。

### 5.7 一次性的网页（`site capture`）

`site capture <网址> [--file <保存的页面>] [--tags a,b] [--no-translate]`：把来源以外的一个公开网页（比如 Goal 为一个 Topic 搜到的一篇）收成保留来源 `_found` 的文章，送进主人 HomeStation 的 Inbox。程序在 `lib/site/capture.ts`；设计来源是 [AI Topic 画报 TODO](<../../../notepads/ai-topic-goal-pictorial-todo.md>) FD1。

**商品页、活动页。** 页面的 JSON-LD 里没有文章类的节点（`Article`、`NewsArticle`、`BlogPosting`、`Report`、`ScholarlyArticle`），而有商品或活动时，第一样收成 `_found` 的记录（§3.7，`section: page`），不收成文章：不翻译、不找正文，`--tags` 不用。`stored` 按 `act`：`new`（`added`）、`revised`（`changed`）、`unchanged`；`detail` 多一项 `record: { type, id, act, summary }`。每次都送 HomeStation（带 `wrapped`），没变的也送：上次没送到的这次送到。`_found` 的记录按 §3.7 保留，清理在每次 capture 时顺带做。

1. **取页面。** 没有 `--file` 时用普通请求（同 `ctx.fetch` 的 UA 和间隔）：`200` 的 HTML 才收；`401`、`402` 是 `auth`；`404`、`410` 和不是网页的（PDF 等）是 `program`；别的状态（`403` 等）是 `program`，并提示用浏览器取；网络错误、`429`、`5xx` 是 `transient`。`--file` 是浏览器保存的页面：HTML 文件，或 `agent-browser run` 为一个返回 `{ url: page.url(), html: await page.content() }`（或只返回 HTML）的脚本打印的 JSON；其中的 `url` 用来解析相对地址，文章的地址仍是命令里的网址。
2. **找正文。** 不写来源包：每个 `<p>`、`<pre>` 把它链接以外的字数记给它的父元素，直接含文字的其他元素记给自己，再各记一半给上一层；记得最多的元素就是正文（`nav`、`aside`、`footer`、`form`、隐藏元素不算），然后同 `ctx.blocks` 变成块，链接至多 20 个；正文只留前 12000 字（一次翻译请求带得下的量），后面的块去掉，全文看原文。开头那块和标题相同的标题块去掉；正文里没有图片时用 `og:image` 作第一张。标题取 `og:title`、JSON-LD 的 `headline`、`<h1>`、`<title>` 中第一个有的；语言取 `<html lang>` 或 `og:locale`；时间取 `article:published_time`、JSON-LD 的 `datePublished` 或正文里的 `<time datetime>`；作者取 `meta author` 或 JSON-LD 的 `author`；摘要取 `meta description`；送 HomeStation 的 `source_title` 是 `og:site_name`，没有时是去掉 `www.` 的主机名。
3. **只收公开页面。** 页面的 JSON-LD 说 `isAccessibleForFree: false`（付费墙）时是 `auth`，不收；核对（§5.3 的单篇规则：有标题、正文至少 200 字、替换字符不过多）不过时，页面上有密码框的是 `auth`（要登录），否则是 `program`：“页面里没有正文”，提示用 `agent-browser` 打开、保存后再给 `--file`。不绕付费墙和登录墙，不借主人的登录态。
4. **存。** 图片、翻译（`--no-translate` 时原文当译文，没有归类标签）、Markdown、FeedObject 外壳和文章同一次同步（§5.1 第 3–5 步），`source` 是 `_found`，图片取一次不成就按 `missing` 发布。外壳的 `tags` 是文章的 `tags` 再接上 `--tags`（至多 13 个，每个至多 64 个字符；以前收这一篇时带的也留着）。
5. **同一个网址再来一次**（按规范化网址的 `<article>`）：
   - 已经是某个来源的文章：不取、不改，原样再送一次 HomeStation（`stored: "source"`，标签不加）。那篇归它的作业管。
   - 已经是 `_found` 的文章，原文没变、`--tags` 都已经在外壳里：不写，原样再送一次（`stored: "unchanged"`；HomeStation 回 `exists`，上次没送到的这次送到）。
   - 原文没变、有新标签：不重取图片、不重译，`rev` 加一、外壳带 `base_on` 和合起来的标签（`stored: "revised"`，HomeStation 回 `replaced`，同 §5.4 的更正）。
   - 原文变了：整个重做一遍，`rev` 加一、带 `base_on`（`stored: "revised"`）。
6. **`feed/_found.json`。** 同 §3.2 的形状，按收进来的时刻从新到旧，至多 100 条；每次 capture 带 `If-Match` 改写它。
7. **清理。** 每次 capture 顺带：`feed/_found.json` 里收进来超过 30 天（主人读过的 180 天）的，先按 §5.4 问 `capture.held`（文章和它的图片），HomeStation 不再 hold 的连同 Markdown、不再被 `_found` 其他文章用到的图片删掉（删不掉就改成立刻过期），从 feed 里去掉。问不到 HomeStation 时这一次不清理。被挤出 feed 的 100 条以外的旧文章只靠桶的过期时间（§2）收走。
8. **送进 HomeStation。** 同 §5.4 的 `capture.put`，`spider` 是 `{ source: "_found", source_title, needs: "http"（有 --file 时 "browser"）, article, url }`。没送到时文章已经存下，命令以 `transient`（HomeStation 不收这个对象时 `failed`）结束；同一条 `site capture` 再跑一次就会送。

输出同其他子命令：stdout 一行 AgentToolResult。成功时 `title` 是 `site capture => done`，`detail`：

```json
{ "article": "0123456789abcdef", "object_id": "cyfeed:…", "url": "<规范化网址>", "title": "<译文标题>", "original_title": "<原文标题>",
  "tags": ["体育", "topic:th-…"], "rev": 1, "stored": "new" | "revised" | "unchanged" | "source",
  "source": "_found", "source_title": "Example Sports", "images": 2, "missing_images": 0, "removed": 0,
  "homestation": { "obj_id": "cyfeed:…", "state": "new" | "exists" | "replaced", "replaced": null },
  "tokens": 1830, "model": "…" }
```

失败时 `title` 是 `site capture => <kind>`，退出码 2：`program`（页面里没有正文、页面不存在、不是网页）、`auth`（要登录或付费，不收）、`transient`（连不上、稍后再试；或者文章存下了、HomeStation 没收）、`budget` / `config`（翻译额度用完 / 没有翻译用的模型）、`failed`（HomeStation 不收这个对象）。参数错误退出码 1，`--file` 读不到退出码 5。还没有 Spider 库时先 `site init`。

### 5.8 看过的商品和活动（`site things`）

`site things [--days 7]`：主人在这个 Agent 的浏览器里看过的商品和活动（`browser.things`，Agent Browser Protocol §7.3：和浏览记录同样的条件、同一个开关，页面 JSON-LD 里的商品、活动节点）收成 `_found` 的记录。程序在 `lib/site/things.ts`。

- 每个页面只收第一样（同 §5.7 的商品页），`section: page`，`needs: browser`，`source_title` 是页面的 `og:site_name`，没有时是去掉 `www.` 的主机名。认不出商品或活动的页面跳过。
- 第一次取最近 `--days` 天的；之后从上一次处理到的时刻接着取，记在作业目录的 `things.json`（`{ "seen_until" }`；不作为作业运行时是当前目录的 `.site-job/_things/`）。
- HomeStation 没送到（连不上）时停在这一页：已经处理的算数，这一页和后面的下次再来（记录已经存下，下次是 `unchanged`，照样送）。HomeStation 不收的对象记一行，接着做后面的。
- 作业结果行的 `metrics`：`{ pages, records, unchanged, skipped, enabled }`，`records` 是写了 `act` 的条数，`enabled` 是假时主人关了浏览记录；HomeStation 没送到时 `kind` 是 `transient`。
- 它只是把浏览器记下的东西做成记录，不再去取页面（图片照常取）。主人在 App 里清除浏览记录时 `browser.things` 一起清掉；已经收成的记录按 §3.7 保留。

## 6. 花园模板的约定

花园是主人的 App，不是这个桶里的页面。

- 花园 App 在 AppDoc 的 `categories` 里声明 `garden`（`["web", "garden"]`）。认一个 App 是不是花园只看这个声明，不看 App 名：「Agent 浏览器」的花园列表（`apps.list` 的 `categories`）和 `site garden grant` 都按它。这是建立在 `web` 类型上的标准，登记在 [PIKG 类型登记表](../../pikg/types.md)，必需的东西是 `web/garden.json`。
- App 的约定（App 名、`web/garden.json`、读取接口的基址、会话令牌、路由、阅读上报）见 TODO §3.12 K12；默认模板和它的说明在 [`src/tools/buckyos-agent/garden-template/`](<../../../src/tools/buckyos-agent/garden-template/README.md>)。
- 花园只经 HomeStation 的读取接口 `/home/<user>/garden/<AppInstanceId>/…` 读数据：`sources.json`、`feed/<source>.json`（§3.2）、`a/<article>.json`（§3.3）、`img/<sha256>.<ext>`、`events.json`（§3.5）、`POST _read`（§3.6）。路径、判定、跨域见 HomeStation 协议与实现。新文章进库后花园直接读到，不用发新版本。
- 文本一律按文本渲染（`textContent`）；链接只放 `http(s)`，“看原文”和没收录的链接在新标签页打开；界面文字跟 `garden.json` 的 `language`。
- 阅读上报只有主人的会话才发，`spider.json` 的 `reading.enabled` 为假时不报，失败不影响阅读。
- Spider 库没有自己的页面：二期个人站的页面和它与 App 之间的消息（`site.*`）已经没有了，重排主机 `reflow.<zone>` 也已下线。
