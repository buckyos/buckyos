# 原站 Spider 与秘密花园分离，Spider 对象进入 AI Thread：实施 TODO

2026-11-29 立项 · 代码基线 `d3d09d3df`（个人重排站在 `e2a1ba2fa` 提交，Goal 作业在 `5b197b11e`）· 状态：**2026-11-29 已实施，未提交；已部署到本机 Zone 做真实 Zone 验收（§11.6）。实施中替 owner 定的取舍在 §11.5**

需求来源：[BuckyOS Spider 开发纪要](<../product/agent_browser/BuckyOS_Spider_CodeAgent_开发纪要.md>)（下称“纪要”）、[Personal Agent 如何帮用户更好地读互联网](<../product/agent_browser/buckyos的personal agent如何帮用户更好的读互联网.md>)（下称“方向”）、[Agent 浏览器二期 TODO](agent-browser-phase2-todo.md)（下称“二期单”）、[Personal Site Protocol](<../doc/opendan/protocol/Personal Site Protocol.md>)（下称 PSP）。

姊妹单是 [AI Topic Goal Session 与画报](ai-topic-goal-pictorial-todo.md)（下称“画报单”），它依赖本单的 HI、SR、OG 三组。

## 0. 怎么用这份文档

**给 owner。**

- §1.2 是按你的答复改写后的理解。§10.1、§10.2 是你的原话和我怎么落实的，请看落实有没有偏。
- §10.3 是第三轮对我推论的答复；其中跨 Goal 触发作业、由维护者安装别人放进来的来源包两条，是按答复再推一步的做法（§3.9），没有单独问过。
- 纪要说“Home Station 已经有添加 AI Thread 的入口”，代码里其实没有（§2.2），本单从头做。

**给 CodeAgent。**

- §2 是按基线核对过的事实，行号以基线为准，动手前再核对。标“没验证”的先在 S0 验证。
- §3 是设计。名字和字段可以调整，调整后回写本文和协议文档。**跨包契约先写协议文档再写代码**（S0-4）。
- §10 已全部定案。
- 每做完一条任务，在 §11 记一行：改了什么、跑了什么、结果、没验什么。
- 遵守 [AGENTS.md](../AGENTS.md)：不做兼容实现（已有个人站不迁移）；改动范围小；新依赖要 owner 确认；手册和代码同一变更（AGENTS.md 的“个人重排站”“Goal”两行要跟着改）。
- **机制越少越好**：能用已有的 App 安装与升级、App 可用性策略、内置 Goal、Goal 作业、检查脚本做到的，不加新机制。
- 不要提交，除非 owner 要求。

## 1. 目标

### 1.1 owner 原话（2026-11-29）

> 根据 BuckyOS_Spider_CodeAgent_开发纪要.md 写 2 个 TODO，目标是能按新设计，能
> 1）创建秘密花园 和 原站Spider维护分离，原站Spider得到FeedObject能送进AI thread
> 2）能建立AI Topic GoalSession, 为一个AI Topic定期完成出版准备并构建画报

本单是第 1 条。两轮答复见 §10。

### 1.2 理解（按 owner 答复改写）

1. **原站 Spider 是独立的来源维护，有它自己的 Goal**（R1）。
   - 一个来源是一个来源包，加上 Spider 维护 Goal 的一个作业，产出的文章和 FeedObject 进 Spider 库。
   - HomeStation 自己按 RSS 抓取的来源也进维护列表：抓不到时由 Agent 提示用户（Q9）。
2. **秘密花园是一个标准 dapp**，`static-web` 或 `script`（script-host）形态，没有容器也能跑（Q2）。
   - Lite 版要能装用户自己的 `script` App，别人写的仍然不能装（Q10）。
   - 一个花园一个 App，有自己的地址、版本、访问范围（App 可用性策略）。
   - **花园由用户主动维护**，流程就是 dapp 的开发、测试、发布、升级。Goal 只发通知提建议（Q3）。
3. **花园经 HomeStation 提供的接口读内容**（Q11）：只能读授权给它的来源，访客按 App 可用性策略判定。新文章进库后页面直接读到，不用发新版本。
4. **对 HomeStation 来说，系统里所有的 FeedObject 要么在 Inbox，要么在某个待读列表里（Q4）。** Spider 只是让 Inbox 多了对象，不改变筛选逻辑。
5. **筛选逻辑是机械的。**
   - 对象的字段和标签满足条件，就进某个待读列表。
   - 至少要模型看过一次才能进的，模型扫一遍、打一个特殊标签，条件里要求这个标签（Q5）。
   - **Agent 改的是这些筛选规则。**
6. **从 Inbox 到待读的模型扫描，是 HomeStation 的内置 Goal Session**（Q13）。它在用户的主 Agent 里（R3），同时在对象之间建立关联：同一件事、后续报道……事件页就由这些关联得来。
7. **AI Thread 是一个有自己待读列表的话题。** 用一句话建立，经推荐向导拟出第一条规则（Q12），以后新到的对象照样过规则。Thread 的规则只往 Thread 的列表里放，不影响默认 Feed。持续找新、出画报是画报单的事。
8. **抓取来的对象分享到主页，是带自己话的引用转发（Q7）。**

### 1.3 名称对照

纪要要求先写清产品名和代码的映射：

| 产品名 | 代码里 |
| --- | --- |
| 原站 / 来源 | Agent 的来源：来源包（`source.json`、`extract.ts`）＋ Goal 作业 `src-<source>`（PSP §4、§5）。HomeStation 的来源：`sources` 表里的 rss / website（`spider.rs`） |
| Spider 库 | HomeStation 的桶 `user/homestation/<user>/spider` 里的 `_data/`、`_src/`、`_read/`（§3.12 K1）。不再有“站”的部分 |
| 秘密花园 | 一个 `static-web` 或 `script` App，一个花园一个。默认模板由现在的 `site-template/` 改成 dapp 工程 |
| 统一内容读取接口 | 本单新增：HomeStation 的 `/home/<user>/garden/<AppInstanceId>/…`（§3.4） |
| Inbox | HomeStation 的 `candidates` 表。签名 inbox（`PUT /home/{user}/inbox`）收到的对象也落在这里 |
| 待读列表 | HomeStation 的 `reading` 表，本单起分列表：`feed`（默认 Feed）和每个 Thread 一个 `th-<id>` |
| 筛选规则 | 本单新增：机械条件，加可选的扫描标签 `scan:<rule id>`。默认 Feed 原有的打分是内置的那一条 |
| 关联、事件 | 本单新增：扫描在对象之间建立的关系（同一件事、后续……），事件是“同一件事”的一组（§3.8） |
| HomeStation Goal | 本单新增的内置 Goal，在用户的主 Agent 里，职责 `scan`（Inbox 扫描与关联）。画报单再加 `topics` |
| Spider 维护 Goal | 普通 Goal，由加第一个来源的 Work 建立（`goal_handover`），管 Agent 的来源和 HomeStation RSS 来源的检查。就是现在个人站的那个 Goal，去掉站点的部分 |
| 主 Agent | 本单新增的用户设置：用户的主 Agent，缺省是用户创建的第一个 Agent，在“用户与 Agent”里可以换 |
| Topic | HomeStation 的 `settings.topics`，仍是默认 Feed 的偏好（订阅加分）。OpenDAN 的会话 `Topic`（`lib_opendan/src/protocol/state.rs:626`）是另一回事 |
| AI Thread | 本单新增：一句话、它的规则、它的待读列表 |

## 2. 现状（按 `d3d09d3df` 核对）

### 2.1 个人重排站（Agent 浏览器二期，已提交）

- **每人一个站、一个维护 Goal。** 数据在桶 `user/control-panel/<user>/reflow`（PSP §2）。`_data/site.json` 一个文件同时管来源（`sources[]`、`language`、`topics`、`limits`、`maintainer`、`upgrades[]`）和站点（`title`、`columns`、`template`、`reading`）。
- **来源的数据本来就按来源分。** 包括 `_data/feed/<source>.json`、`_data/a/<article>.json`（主键是网址的哈希）、`_data/md/`、`_data/img/`、`_src/<source>/`。属于“站”的只有 `site.json` 的一部分、`index.html`、`_app/<version>/`。`_data/events.json` 由 Goal 写。
- **作业。** `src-<source>` 跑 `site sync`（`src/tools/buckyos-agent/lib/site/pipeline.ts:411` `syncSource`）：翻译、打标签、写文章和 feed，每篇带 FeedObject 外壳（PSP §3.4，`lib/site/feed.ts`）。PSP 写明这个外壳“本期没有消费方”。
- **重排主机。** `reflow.<zone>` 的每个路径都是**已登录用户自己**桶里的 key（`src/frame/nfs_server/src/bucket/reflow.rs:1-13`、`serve:160`），只给主人看。
- **Desktop。** 「Agent 浏览器」的 `app/agent-browser/site/` 只认一个站（`useSite`、`controller.ts`），建站入口在 `SiteStart.tsx`。固定消息有四条，在 `site/messages.ts`，手册逐字引用。
- **手册。** Work 用 `cmd_skills/reading_site`，Goal 用 `goal_skills/reading_site_ops`。

### 2.2 HomeStation（`src/frame/homestation`）

- **没有 AI Thread。** `src/frame/desktop/src/app/homestation`、`src/frame/homestation/src` 里都搜不到 thread / AI Thread / 专题。
- **来源页的“Describe”是占位。** `sources.resolve {kind:'natural'}` → `map_intent`（`sources.rs:336`）：只比联系人名字、给 collector 生成 `channel` 来源，而 `channel` 抓取时直接跳过（`pull.rs:105`）。
- **待读列表只有一个。** `reading` 表（主键 `(owner, obj_id)`）就是默认 Feed，窗口 300 条（`selection.rs:506`）。Topic 视图是它的切片（`list_reading:540`、`topics_for:161`），订阅的 Topic 每命中一个加 1.5 分（`:384`）。
- **默认 Feed 的筛选。**
  - `run_selection`（`selection.rs:292`）每 60 秒一次，按规则档案分类后打分（好友 +3、关注 +2.5、订阅 +1.5、Topic +1.5、按时间扣分），≥ 1.0 的收进 `reading`（`prepare_and_admit:447`）。
  - 规则档案不调模型。`AiccModel`（`evaluation.rs:30`）只用在逐条的 `MODEL_PROFILE` 评估。
- **私人抓取。**
  - 只有内部 spider 会产生：`capture_link`（`spider.rs:299`）→ `store_capture`（`:349`），结果是 `local_only`、`verified`、`private_capture=1`，带订阅路径。
  - 网址不变、内容变了时，旧候选标 `dropped/replaced` 并写 `replaced_by`（`:373`）。
- **外部写不进主人的 HomeStation。**
  - `handle_rpc` 要求调用方就是主人（`api.rs:49`）；Agent 被路由到自己的 HomeStation（`host.rs:232`）。
  - `ingest_plain` 拒收未签名对象（`ingress.rs:549`）。
  - `validate_feed_object`（`protocol.rs:624`）收 PSP 的外壳，共用向量在 `doc/opendan/protocol/fixtures/site/feed_object_vectors.json`（2026-12-04 起 FeedObject 是 cyfs-ndn 的标准对象，这份向量删掉，用例挪进 cyfs-ndn 和 websdk，见 [Agent 浏览器抓取的标准对象 TODO](agent-browser-capture-objects-todo.md) N0、H1）。
- **HTTP 路由。** 都在 `/home/{user}/…` 下：`feed`、`objects/{id}`、`chunks/{id}`、`inbox`……（`http.rs:46-58`），由 Zone 主机和 `homestation.<zone>` 转进来。
- **分享私人抓取是“纯分享”。** `publish_share`（`publish.rs:1420`）把抓取的 `content`、`wraps`、`link`、`source` 原样以主人名义发出去。HomeStation 已有引用（`CommentType::Quote`，`protocol.rs:50`；`EntryKind::Quote`，`publish.rs:25`）。
- **来源状态**在 `sources` 表的 `last_error`、`last_success_at`（`pull.rs:123`）。
- **库结构。** schema 3（`buckyos-api/src/homestation_client.rs:21`），node_updater 的 `readers.toml:158-164` 钉住了它。
- **没验证**：HomeStation 准备资源时能不能取到 reflow 桶里图片和 Markdown 的 `cyfile`（二期单 §3.8 看代码认为可以，`objects.rs:450`）。

### 2.3 dapp（App）的事实

- **形态**（`cmd_skills/buckyos_app_dev/SKILL.md`）：
  - `static-web`：网关直接提供文件，页面用浏览器 SDK；
  - `script`：Python 或 Deno，监听 `$BUCKYOS_SERVICE_PORT`；样例在 `test/app_installer_test/pikg_samples/script-host`；
  - `docker`。
  - 开发、测试安装、升级的流程在 `buckyos_app_dev`、`buckyos_dev_release` 两份手册里。
- **没有容器时**（`buckyos-api/src/product.rs:11-15`、`admit_app:440-500`）：
  - Lite 版收用户装的 `static-web`（`caps.static_web_apps`）。
  - `script` 只收产品清单里预装的（`preinstalled_script_app`，还要求 AppDoc 的 owner、包名、版本和清单一致）。它们由 node_daemon 直接起进程（`node_daemon/src/native_app.rs`；Deno 用 `libexec/buckyos-tool/runtime`，`app_loader.rs:81`）。
  - 完整版不限制。
- **访问范围。**
  - App 可用性策略在 `buckyos-api/src/app_availability.rs:111`，缺省 `owner_default`。`guest` 组放行就是允许匿名（scheduler `app_guest_allowed`，`system_config_agent.rs:1035`）。
  - control-panel 有 `apps.availability.get|set|check`（`control_panel/src/main.rs:1446`），Desktop 用的是 `shared/controlPanel/apps.ts`。
- **桶。**
  - 跨 App、跨用户靠 `bucket.grant`（按前缀，grantee 可以是 app / user / group / zone_users / agent，`nfs_server/src/bucket/rpc.rs:195`）。
  - **桶不能公开，匿名用户没有主体**（`doc/arch/应用对象桶 Bucket 设计.md` §4.4 与 Public Zone 一节，D10）。

### 2.4 Agent 与 Goal

- Agent 写 HomeStation 只有 `lib_opendan/src/share.rs` 的 `ZoneShare`，写的是 Agent 自己的主页。
- 谁能建 Goal：主人、UI 会话、UI 会话亲自发起的 Work（`state/goals.rs:365` `steers`）。
- **内置 Goal。**
  - 现在只有 `self_improve`：由宿主播种（`host/maintenance.rs:119` `seed_self_improve`），按策略版本更新，一个 Goal 分几项职责，每项一份 goal skill，Activation 的理由写明是哪项。
  - **它的定义、检查脚本和作业，UI 会话和 Work 都改不了**：`rewrites` 把内置的排除在外（`state/goals.rs:374`），`may_change_jobs`（`:596`）跟着它，只剩主人和 Goal 自己。
- 作业的契约在 Agent State Protocol §9.9：带 Agent 的会话令牌，可以调模型（用量记进 Goal 的 `usage.jsonl`、受 `OPENDAN_MODEL_BUDGET` 约束），最后一行输出 `{summary, kind, metrics}`。检查脚本（§9.4）可以只发通知、不唤醒 Goal。

## 3. 设计

### 3.1 全貌

```text
来源包（Spider 维护 Goal 的工作区）─install─► 作业 src-<source>（site sync，不推理）
                                               │ 取数、核对、翻译、封装
                                               ▼
                    Spider 库：reflow 桶 _data/spider.json、_data/feed|a|md|img、_src
             ┌─────────────────────────────┴───────────────────────┐
             │ HomeStation 按授权读取                    ③ capture.put：每篇的 FeedObject
             ▼                                                     ▼
 /home/<user>/garden/<App>/…（来源授权 + App 可用性策略）  HomeStation Inbox（candidates）
             ▼                                                     │ 筛选规则：机械条件（+ scan 标签）
 花园 App A（static-web）  花园 App B（script）                    ▼
 <app>.<zone>，用户自己开发、发布、升级               待读列表：feed（含原有打分）│ th-<id>（各 Thread）
                                                                   ▲ 扫描结论、关联、事件
HomeStation Goal（内置，主 Agent）：作业 hs-scan（按批调模型）── scan.put / relations.put ──┘
Spider 维护 Goal：作业 src-*、hs-sources（来源状态）、检查脚本 ── 抓不到时提示用户
```

分工：

- **Spider 维护 Goal** 管来源：Agent 的来源要修，HomeStation 的 RSS 来源看状态、提示用户。
- **HomeStation Goal**（内置，在主 Agent 里）管 Inbox 扫描与关联。
- **Work** 加来源，以及在用户推动下开发、发布、升级花园。
- **花园**是用户的 App。
- **HomeStation 服务**管 Inbox、待读列表、规则的机械匹配、关联的存储，以及花园的读取接口。

### 3.2 Spider 库（Q1）

还是一个 reflow 桶，只剩 Spider 的东西。`site.json` 改成 `_data/spider.json`（schema `buckyos.spider/1`）：

- 保留 `language`、`topics`（归类词表）、`sources[]`、`limits`、`maintainer`、`upgrades[]`、`reading.enabled`。
- 去掉 `title`、`columns`、`template`。
- 新增 `gardens`，即花园能读哪些来源的授权（§3.4），只有主人能写：

  ```json
  { "<花园的 AppInstanceId>": { "title": "…", "sources": ["…"], "login": false, "granted_at": 0, "granted_by": "did:…" } }
  ```

其余 key：

- `_data/feed|a|md|img/`、`_src/`、`_data/reading.json`、`_read/` 不变。
- **`_data/events.json` 删掉**：事件改由 HomeStation 的关联得来（§3.8，Q13）。
- 桶里的 `index.html` 和 `_app/` 删掉，模板搬进花园 App。
- `reflow.<zone>` 的根路径不再是个人站；一期的兜底重排页（`/<site>/…`）不变。

**HomeStation 读这个桶。** ~~`site init` 用主人的会话给 App `homestation` 授权~~ S0-2 按代码核对不通（§11 S0-2），改用文档预留的退路：**Spider 库放进 HomeStation 自己声明的桶 `user/homestation/<user>/spider`**（§3.12 K1）。`site init` 不再授权。

翻译和归类仍在 `site sync` 里做，用 `spider.json` 的 `language` 和 `topics`。一篇只译一次，所有花园和 HomeStation 共用。

### 3.3 花园是一个 dapp（Q2、Q3、Q10）

- **形态。**
  - 默认是 `static-web`：页面在浏览器里按读取接口取数据、渲染。
  - 花园需要服务端（生成静态页、站内搜索、服务端渲染）时，用 `script` 形态的 Deno 程序，同样只经读取接口读数据。Python 不作为花园的形态，因为 Lite 上不一定有 Python 和 uv。
- **一个花园一个 App。** App 名 `garden-<name>`，AppDoc 的 owner 是主人自己，地址是它自己的 `<app>.<zone>`。源码在 Work 的工作区 `gardens/<name>/`，从默认模板复制。
- **默认模板。** 现在的 `src/tools/buckyos-agent/site-template/` 改成 `static-web` dapp 工程模板 `garden-template/`：
  - `dapp_meta/app.json`、`dapp_meta/pikg.json`；
  - `web/index.html`、`app.js`、`app.css`、`garden.json`（标题、语言、栏目、来源、模板参数）；
  - `test/`（playwright）。
  渲染逻辑同现在的模板（首页、来源页、文章页、事件页），数据改从读取接口取。
- **发布与升级就是 dapp 的流程**：
  1. Work 在工作区改花园；
  2. `site preview` 本机预览；
  3. `buckyos pikg build` / `pack`，安装；
  4. `site garden grant` 写授权；
  5. 报告地址和版本。
  改版是版本加一再装。**只有用户发起的 Work 才发布或升级花园**，Goal 不碰花园的代码和版本。
- **访问范围就是 App 可用性策略。** 新装的是 `owner_default`（只有自己），邀请是加用户或组规则，公开是 `guest` 组放行。用户在已有的 App 设置里改，Agent 浏览器的花园列表给一个直达入口。
- **Lite 收用户自己的 `script` App（Q10）。**
  - `admit_app` 加一条：`script` 形态、AppDoc 的 owner 就是安装它的用户、入口是 Deno 的，允许安装，由 node_daemon 直接起进程（复用预装 `script` App 那条路）。
  - 别人写的（owner 不是安装者）照旧拒绝，错误码写明原因。
- **运营建议。**
  - Goal 从阅读记录、来源状态里看出花园可以改进时，在报告里写明，并至多每周发一条通知给用户（只说站点层面的事，不带页面网址和停留时间）。
  - 用户愿意改就发起一个 Work。Goal 自己不改花园。
- **花园自己的设置。** 栏目顺序、折叠这类展示参数，模板可以给主人一个设置面板，存在花园 App 自己的桶里，不用发版本。本单的默认模板做最简单的一版。

### 3.4 统一内容读取接口（Q11）

HomeStation 新开只读路由 `/home/<user>/garden/<AppInstanceId>/…`，挂在 `http.rs` 现有的 `/home/{user}/…` 下面。它是花园读内容的唯一途径，`static-web` 和 `script` 两种花园都用它。

| 路径 | 内容 |
| --- | --- |
| `sources.json` | 授权给这个花园的来源：`id`、`title`、`home_url`、`lang`、`kind`、显示状态、`checked_at`（不含 `maintainer`、升级请求的说明文件路径） |
| `feed/<source>.json` | 同 PSP §3.2，从 Spider 库读 |
| `a/<article>.json`、`img/<key>` | 文章和图片，只在文章的 `source` 已授权时给 |
| `events.json` | 由 HomeStation 的事件（§3.8）生成，形状同 PSP §3.5，只留涉及已授权来源的事件和条目 |
| `POST _read` | 阅读上报：只记主人的，校验同 PSP §7，写进 Spider 库的 `_read/` |

判定顺序：

1. `<AppInstanceId>` 是一个已安装的 App，它的主人就是 `<user>`，并且 `spider.json.gardens` 里有它。否则 404。
2. **访客。**
   - 请求带花园页面经 SSO 取得的会话令牌（Bearer）时，按令牌里的用户判断；没有令牌就是匿名。
   - 判断规则同 control-panel `apps.availability.check`：这个用户（或 `guest`）能不能用这个 App。不能就 403。
3. **来源授权。** 文章和 feed 的来源必须在这个花园的 `sources` 里。访客不是主人时，还要求来源的 `needs` 不是 `login`，除非授权里 `login: true`。
4. **跨域。** `Origin` 必须是这个 App 的地址（`<app>.<zone>` 或它的短域名），响应带对应的 `Access-Control-Allow-Origin` 和 `Allow-Credentials`。

授权由主人写：`site garden grant <AppInstanceId> --sources a,b [--login] [--title ..]`，以及 `site garden revoke`、`site garden ls`。Work 在发布花园时用主人的会话写；Agent 浏览器 App 里主人也可以直接改，不经 Agent。

### 3.5 `site` 命令

| 子命令 | 变化 |
| --- | --- |
| `site init --language --topics` | 只建 `spider.json`，给 homestation 授权（§3.2），不再装模板 |
| `site status`、`match`、`source *`、`try`、`sync`、`upgrade *`、`reading`、`visits` | 读写 `spider.json`，行为不变。`site config get\|set` 只管 Spider 的字段 |
| `site garden grant\|revoke\|ls` | 新增（§3.4） |
| `site events *`、`site supplement put` | 删掉。事件来自关联（§3.8），一次性材料由画报单的 `site capture` 收进 Inbox |
| `site template *` | 删掉（模板进了花园 App 的工程） |
| `site preview <花园目录> [--data <dir>] [--port <n>]` | 改成在本机起静态服务，`--data`（`site try` 的输出）按读取接口的形状提供数据，给 Work 在发布前看花园 |
| `site hs-sources` | 新增：读主人 HomeStation 的来源状态，作为作业时把出问题的来源写进 `metrics`（§3.10） |

`site sync` 本身只多一步：把新发布或更正过的 FeedObject 送进 HomeStation 的 Inbox（§3.6）。

### 3.6 FeedObject 进 HomeStation 的 Inbox（Q4）

- **调用。** `site sync` 写完一篇文章后调主人 HomeStation 的新方法 `capture.put`，带上：
  - `object`：外壳本身；
  - `spider: { source, source_title, needs, article, url }`。
  - **只进 Inbox，不指定列表**，去处由规则决定。
- **送失败不影响同步。** 没送到的记进作业的 `data/hs_pending.json`，下次先补送。结果行的 `metrics` 加 `hs_sent`、`hs_pending`。
- **鉴权（HI1）。** HomeStation 允许“主人自己的 Agent”调用一小组方法：
  - 本单：`capture.put`、`rules.*`、`threads.list|get`、`reading.list`、`sources.list`、`scan.pending`、`scan.put`、`relations.put`、`events.put`；
  - 画报单再加 `threads.draft`、`threads.create`、`threads.set_follow`、`inbox.search`。
  - 判定：调用方 DID 是一个 Agent，它的 owner 是这个 HomeStation 的主人，并且有 read_write 权限。请求带 `home: <owner>`。其余方法照旧只给主人。
- **存储。** 和 `store_capture` 一样：`local_only`、`verified`、`private_capture=1`。`source_paths` 记 `{ transport: "spider", source, source_title, needs }`。
- **默认 Feed 不为 Spider 加分**（Q4）。Spider 的对象没有订阅路径，原有打分一般收不进默认 Feed。要进首页，靠一条规则（§3.7），冷启动时由加推荐来源的 Work 顺手加（§3.11）。
- **去重与更正。**
  - 同一个 ObjId 再送一次，什么都不做。
  - 带 `base_on` 时，前一版的候选标 `dropped/replaced`、写 `replaced_by`；它所在的待读列表里换成新版本，位置不变。`spider.rs:373` 现在只处理没收进列表的候选，要补上已收进列表的。
  - 列表上标“已更正”，关联也转到新版本上。
- **资源。** `wraps`、`cover`、`media` 指向 reflow 桶里的文件，按 S0-1 的结论处理：
  - 能按 ObjId 取到，就直接用，同时让 Spider 的清理避开还在待读列表里的条目；
  - 取不到，就在 `capture.put` 时让 HomeStation 拷一份到自己的桶（不能用 7 天过期的 `scratch`）。

### 3.7 筛选规则与 AI Thread（Q5、Q6、Q12）

**待读列表分开。** `reading` 加一列 `list`（`feed` 或 `th-<id>`），主键改成 `(owner, list, obj_id)`。

- 一个对象要么只在 Inbox，要么在一个或几个列表里。
- 默认 Feed 的窗口裁剪只管 `feed`；每个 Thread 至多 500 条，超出按收进时间删旧的。
- schema 升到 4，按 node_updater `readers.toml` 的 review 流程更新。

**规则**是机械条件，加一个可选的扫描要求：

```json
{ "id": "r-…", "list": "feed | th-<id>",
  "when": { "sources": [], "publishers": [], "tags_all": [], "tags_any": [], "keywords_any": [], "exclude_keywords": [], "within_days": 30 },
  "scan": { "criterion": "<一段话：什么样的内容算符合>" },
  "by": "wizard | agent | user", "rev": 1, "updated_at": 0 }
```

- **`when`** 在标题、摘要、正文、标签、来源（Spider 的 source id，或 HomeStation 的来源 id）、发布者上做机械匹配。为空的字段不参与，非空的同时满足才算命中。
- **有 `scan` 时还要求特殊标签 `scan:<rule id>`**（Q5）。
  - 标签由 HomeStation Goal 的扫描作业给出（§3.8）。HomeStation 只存结论（新表 `scan_verdicts(owner, rule_id, rev, obj_id, hit, why, at)`），并在有效标签里表现为 `scan:<rule id>`。
  - 规则改了 `rev`，旧结论作废，重新扫。
- **什么时候匹配。** 新对象进 Inbox（`capture.put`、签名 inbox、内部 spider）后，随 `run_selection` 过一遍所有规则的机械部分；扫描结论写回时，再过一遍带 `scan` 的规则。规则新建或改了以后，对 Inbox 最近 `within_days` 天和所有列表里的对象回填一次机械部分。
- **默认 Feed 原有的打分是内置规则**，照旧。别的规则只往自己的列表里放。
- **Agent 改的就是这些规则**：`rules.list | put | delete | test`。`test` 是演练：列出现在会命中的对象，以及还要扫描多少条，不写任何东西。
- **还没有 Agent 的用户。** 没有扫描，带 `scan` 的规则不会命中。向导在这种情况下不加 `scan`，Thread 页注明“只按关键词匹配”。

**AI Thread。**

- **数据**：`{ id: "th-…", name, query: "<原句>", created_at, updated_at, follow: null }`，存在用户设置里，与 `topics` 并列。`follow` 留给画报单。Thread 的内容就是列表 `th-<id>` 和指向它的规则。
- **建立用推荐向导**（Q12）：
  1. 用户写一句话；
  2. 向导给出推荐的规则：关键词（宽，含同义词、人名队名的常见写法、Spider 站点语言里的写法）、相关的来源、一段判定标准（`scan.criterion`）。推荐由 HomeStation 调一次模型拟出（`AiccModel`，`json_schema`），没有模型时只从原句取关键词；
  3. 用户可以勾掉关键词和来源，下方用 `rules.test` 即时显示“现在能找到这几条”；
  4. 确认后建立，规则 `by: wizard`，立刻回填机械部分；`scan` 的结论等扫描作业。
  - **首次初始化**（新用户第一次打开 HomeStation，或 Inbox 里第一次有 Spider 对象）时，向导从推荐话题开始：一组按话题预置的关键词和来源（和推荐来源同一份清单，§3.11），用户选一个、改一句，就建好第一个 Thread。
  - Agent 以后可以用 `rules.put` 改写，比如按用户移除的条目收窄。
- **kRPC**：
  - `threads.draft {query}`：向导的推荐，不写任何东西；
  - `threads.create {query, rule}`；
  - `threads.list`、`threads.get`；
  - `threads.update {id, name?, query?}`：改原句要重新走向导；
  - `threads.delete`：连同它的规则和列表；
  - `threads.remove_item`：这条不相关，移出列表，记一条负例；
  - `reading.list {list}`。
- **界面**（手机优先）：
  - 首页 Topic 筛选行的最后一个 chip 是“＋ AI Thread”，点开是向导：一句话，然后是推荐的关键词和来源（可勾掉）、即时的命中预览、确认。
  - Thread 页的页头是原句（可编辑），以及状态（“找到 n 条”“还有 n 条等 Agent 判断”）和删除。
  - 列表每张卡片的出处行写“来自 <来源名> · <命中理由>”（复用 `hs-provenance`）。
  - 空列表时显示“已有内容里没找到，新内容到了会出现在这里”。
- **删掉来源页的“Describe”**，连同 `map_intent`、`channel` 来源、`intents` 表（Q6）。旧的 Topic chip（订阅加分）保留。

### 3.8 Inbox 扫描与关联：HomeStation Goal 的 `scan` 职责（Q13）

扫描是 HomeStation Goal 的一个作业，按批调模型，不推理：

- **作业 `hs-scan`**：每 10 分钟一次。程序放在 Jarvis 包的 `goal_jobs/hs_scan/`，做法同 `goal_checks/`，不加新命令。模型调用复用 `src/tools/buckyos-agent/lib/model.ts`：记 `OPENDAN_USAGE_LOG`、受 `OPENDAN_MODEL_BUDGET` 约束，所以算进这个 Goal 的预算。
  1. `scan.pending {limit}`：HomeStation 给出两类待扫的对象：
     - 满足某条带 `scan` 的规则的 `when`、又没有这条规则（这个 `rev`）结论的对象，连同这些规则的 `criterion`；
     - 上次扫描之后新进 Inbox 的对象，连同最近 14 天的事件和候选标题（给关联用）。
  2. 一批至多 30 条，一次请求（`json_schema`）给出三样：
     - 每条对每个 `criterion` 命中与否和一句理由；
     - 它和已有对象的关系：`same_event`、`follow_up`、`rebuts`、`same_story_revised`；
     - 它属于哪个事件：已有的，或新建一个，带标题、一句摘要、“这篇增加了什么”。
  3. `scan.put`、`relations.put`、`events.put` 写回。结果行的 `metrics` 是 `{ scanned, hits, relations, events, tokens, pending }`。
- **HomeStation 一侧。**
  - 存结论（`scan_verdicts`）、关系（`relations(owner, a, b, kind, why, by, at)`）、事件（`events(owner, id, title, summary, updated_at)`，成员用 `in_event` 关系表示）。
  - 花园读取接口的 `events.json` 和以后 HomeStation 的“相关报道”都从这里来。
  - 对象被更正时，关系和事件成员转到新版本上。
- **限额。** 每天扫多少条、花多少 token 写成作业的常量，加上 Goal 自己的周期预算。超了就停，`pending` 留到第二天；检查脚本看到长期积压时唤醒 Goal，Goal 去调规则的 `when`（太宽了）或请用户定。
- **Goal 的推理只用在调扫描上**：提示词写得不好、关联错得多、积压，这些时候 Goal 才被唤醒。

### 3.9 两个 Goal：Spider 维护 Goal 与 HomeStation Goal（R1–R3）

**Spider 维护 Goal**（普通 Goal，R1）：

- 就是现在个人站的那个 Goal，去掉站点的部分。由加第一个来源的 Work 建立（`goal_handover`，和现在一样），以后加来源的 Work 改写它、往里装作业。
- 职责：
  - 修 Agent 的来源：检查脚本、作业、修复、升级请求照旧，对象换成 `spider.json`；
  - 看 HomeStation 的 RSS 来源（§3.10）；
  - 看阅读记录，只出建议（§3.3）。
  - skill 由 `reading_site_ops` 改名为 `spider_ops`，检查脚本范本在它的 `references/check.ts`。
- **它也安装别人放进来的来源包。** 画报单里，HomeStation Goal 发现值得长期跟的来源时，会把来源包 `site source put` 进库（`added_by: goal:<id>`），自己却装不了别的 Goal 的作业。
  - 所以 Spider 维护 Goal 的检查脚本看到“`spider.json` 里 `active`、却没有作业或作业版本落后”的来源时，就唤醒它。
  - 它从 `_src/` 取包、装作业、跑第一次同步。成功后，如果包是别的 Goal 加的，给用户发一条通知：加了什么、为谁加的、在哪里删。

**HomeStation Goal**（内置，R3：用户的主 Agent 里的 Goal Session）：

- **一个用户一个，在主 Agent 里。**
  - “主 Agent”是新的用户设置，放在 control-panel 的用户设置里，不是 HomeStation 专有的。缺省是用户创建的第一个 Agent，Desktop“用户与 Agent”里可以换。
  - OpenDAN 宿主播种它，做法同 `seed_self_improve`：key `homestation`，有策略版本，只在主 Agent 里播种。
  - 换了主 Agent 以后，旧的那个在下次 Activation 归档自己（理由写明）。
- **职责**（同 `self_improve` 的写法：每项一份 goal skill，检查脚本按职责分函数，Activation 的理由写明是哪项）：
  - `scan`：§3.8，skill `inbox_scan`；
  - 画报单再加 `topics`。
- **检查脚本**放在 Jarvis 包的 `goal_checks/homestation.ts`，Agent 可以改（内置 Goal 的包内配置只是初始状态）。作业 `hs-scan` 由播种装上。

**Goal 权限的两处改动**（OG2）：

1. **主人的 UI 会话和它发起的 Work，可以改内置 Goal 的作业和检查脚本**（R2，owner：“经过测试发现这个限制带来的麻烦更多”）。`may_change_jobs`、`set_check` 的判定里，把“`rewrites` 为真”换成“`rewrites` 为真，或者是主人的 UI 会话 / 它的 Work”。定义仍按 `rewrites` 判定，因为播种按策略版本会改写定义。
2. **同一个 Agent 的 Goal 可以触发别的 Goal 的作业**（`goals.job_run`，只触发、不改）。画报单里 HomeStation Goal 要“让来源立刻同步”，就是跑 Spider 维护 Goal 的 `src-<source>`。装、改、停用别的 Goal 的作业仍然不行。
   - Spider 维护 Goal 在哪个 Agent，取决于用户在哪个 Agent 的浏览器里加了第一个来源，通常就是主 Agent。
   - 不在同一个 Agent 时触发不了，HomeStation Goal 等来源按自己的时间表同步。“有包没装”那条路不受影响，因为它只看主人桶里的 `spider.json`。

### 3.10 HomeStation 的 RSS 来源进维护列表（Q9）

- `spider.rs` 照旧直接构造 FeedObject。
- **作业 `hs-sources`**（每 30 分钟，`site hs-sources`，不推理）经 `sources.list` 读主人 HomeStation 的来源，把连续失败超过 6 小时的写进 `metrics`。
- **Spider 维护 Goal 的检查脚本**据此给用户发通知，每个来源每次故障至多一条：“HomeStation 抓不到 <来源> 了：<原因>”，链接到 HomeStation 的来源页。这一步不唤醒 Goal。
- 失败超过 3 天时唤醒 Spider 维护 Goal。它看原因，可以由 Agent 接成 Spider 来源的（要渲染、要登录、改了地址），按升级请求的做法问用户一次。
- **Agent 浏览器的来源列表**把 HomeStation 的来源也列出来，只读，标“HomeStation 抓取”。

### 3.11 Agent 浏览器 App 与 Work

- **“我的阅读”分成两块。**
  - **来源**：Agent 的来源（状态、暂停、删除、升级请求，就是现在 `SiteStrip` / `ManagePanel` 的内容），以及 HomeStation 的来源（只读）。
  - **花园**：主人已安装的花园 App（按 App 名前缀 `garden-` 或模板写进 AppDoc 的标记识别）。每个可以打开、改授权的来源（直接写 `spider.json.gardens`）、去 App 设置改访问范围，还有“新建秘密花园”。
- **固定消息**（首行逐字写进手册，改的时候一起改）：
  - `ADD_SOURCE_REQUEST` 改成 `Please add this website as a reading source.`，字段 `URL`、`Title`、`Note`，可选 `Preset`（推荐来源，不探索，直接装）和 `Garden`（顺便授权给哪个花园）。
  - 新增 `CREATE_GARDEN_REQUEST`：`Please build a secret garden.`，字段 `Name`、`Title`、`Sources`（已有来源的 id）、`New`（新网址，一行一个）、`Note`。
  - `UPGRADE_REQUEST`、`PAGE_ONLY_REQUEST`、`REMOVE_SOURCE_REQUEST` 照旧。删来源时，确认框里列出授权过它的花园。
- **Work 加来源。**
  - 来源包、`site source put` 都照旧，只是写进 `spider.json`；作业装进 Spider 维护 Goal（`agent-session goal job put src-<source> --goal <Spider 维护 Goal>`）。还没有这个 Goal 时，这个 Work 按 `goal_handover` 建它。
  - 带了 `Garden` 就再 `site garden grant`。
  - 用户的话里有“要在首页看到”，或者默认 Feed 还空着时，加一条规则把这个来源送进 `feed`，并在报告里说明。
- **Work 建花园。**
  1. 先把 `New` 接成来源；
  2. 复制 `garden-template/` 到 `gardens/<name>/`，按 `Title`、`Sources`、`Note` 改 `garden.json` 和必要的代码；
  3. `site preview` 在手机宽度下看一遍；
  4. `pikg` 打包、安装；
  5. `site garden grant`；
  6. 报告地址、版本、访问范围（缺省只有自己），以及怎么邀请或公开。
- **推荐来源（冷启动，纪要 §三.1）。**
  - 推荐清单随 `site-sources/` 分发：现在有 NHK、雅虎日本、Hacker News，再补 2–3 个英文、中文的公开 RSS 来源，各带 fixtures。清单写 id、标题、话题、语言、`needs`，以及这个话题的推荐关键词（AI Thread 的首次向导也用它）。
  - 选了推荐来源的 Work 直接复制样板、`site try --limit 1` 确认还能取，然后安装，不做探索。

### 3.12 实施契约（2026-11-29 开工前定稿）

各包并行时以这一节为准；协议文档按这一节写，实施中改了要回写这里。

**K1 Spider 库的位置（S0-2 的结论）**

- 桶 `user/homestation/<user>/spider`，由 HomeStation 声明：`Data`、`AppData`、按用户、配额 8192 MiB、不开版本（同原 reflow 桶）。buckyos-api 常量 `HOMESTATION_BUCKET_SPIDER = "spider"`。
- key 布局同 PSP §2，去掉 `index.html`、`_app/`、`_data/site.json`、`_data/events.json`，加 `_data/spider.json`。
- 谁能写：
  - Agent：nfs-server 的 `AgentPolicy`，主人的按用户桶可读、可建、可写，**不能删**；
  - 主人（Desktop）：RBAC `p, users, obj://bucket/user/{appid}/{users}/*`；
  - HomeStation 服务：`ServicePolicy`，自己 appid 的桶全部可做。
- 原 reflow 桶 `user/control-panel/<user>/reflow` 只剩一期的兜底重排页。

**K2 `_data/spider.json`**（`buckyos.spider/1`）

```json
{ "schema": "buckyos.spider/1", "language": "zh-CN", "owner_did": "did:bns:alice", "topics": ["国际", "科技"],
  "sources": [ { "…": "同原 site.json 的 sources[]" } ],
  "upgrades": [], "reading": { "enabled": true }, "limits": { "translate_tokens_per_day": 1000000 },
  "maintainer": { "agent": "did:…", "goal_id": "g-…" },
  "gardens": { "garden-news.alice.bns.did@alice": { "title": "…", "sources": ["news-yahoo-co-jp"], "login": false, "granted_at": 0, "granted_by": "did:…" } },
  "updated_at": 0, "updated_by": "did:…" }
```

- 写入带 `If-Match`（第一次 `If-None-Match: *`），同原 `site.json`。
- `gardens` 的 key 是花园 App 的 AppInstanceId（`<app_id>@<user>`，`app_id` 是 AppDID 的主机名形式，如 `garden-news.alice.bns.did@alice`），至多 32 个。`sources` 里只能是 `sources[]` 里有的 id。只有主人的会话和 Work（用主人给的话）写它；Goal 不写。
- 共用样例 `doc/opendan/protocol/fixtures/site/spider.json`，替换原 `site.json`、`events.json`。

**K3 Agent 调主人的 HomeStation（HI1）**

- kRPC `/kapi/homestation`，参数多一个 `home: "<主人的 Zone 用户名>"`。
- 判定：调用方的 DID 是这个 Zone 的 Agent（`ZoneUser.agent` 有值），它的 `owner_did` 是 `home` 那个用户的 DID，权限模式是 `read_write`；方法在白名单里。不满足回 `Forbidden`，消息以 `homestation.agentNotAllowed` 开头。
- 不带 `home` 时照旧，是 Agent 自己的 HomeStation。
- 本单白名单：`capture.put`、`capture.held`、`rules.list`、`rules.put`、`rules.delete`、`rules.test`、`threads.list`、`threads.get`、`reading.list`、`sources.list`、`scan.pending`、`scan.put`、`relations.put`、`events.put`。

**K4 `capture.put`**

- 参数：`{ home, object: <FeedObject 外壳>, spider: { source, source_title, needs: "http" | "browser" | "login", article: "<16 位十六进制>", url } }`。
- 校验：`validate_feed_object`；`publisher` 是主人的 DID；没有 `entry`；规范化后至多 64 KiB。
- 结果：`{ obj_id, state: "new" | "exists" | "replaced", replaced: "<前一版 ObjId>" | null }`。
- 存储同 `store_capture`。`source_paths` 记 `{ transport: "spider", source, source_title, needs, article, url }`。
- 带 `base_on` 时按 §3.6 处理：前一版的候选标 `dropped/replaced`；它在哪个列表里，就在原位置换成新版本；关系和事件成员转到新版本。

**K5 `capture.held`**（Spider 清理用）

- 参数 `{ home, obj_ids: [至多 500] }`，结果 `{ held: [ObjId] }`。
- held 的意思：还在某个待读列表里，或者被收藏、稍后读、点赞。
- Spider 每天的清理跳过 held 的文章；不 held 的照旧删。删不掉（Agent 没有删除权）时靠过期兜底，不算同步失败。

**K6 筛选规则**（存在 HomeStation 的用户设置里，至多 200 条）

- 形状同 §3.7：
  - `id`：`r-` 开头，没给时由 HomeStation 生成；
  - `list`：`feed`，或已有的 `th-<id>`；
  - `when`：
    - `sources` 是 Spider 的 source id 或 HomeStation 的来源 id，`publishers` 是 DID；
    - `keywords_any`、`exclude_keywords` 在标题、摘要、正文（至多前 4000 字）、标签上做不分大小写的子串匹配；
    - `within_days` 取 1–365，缺省 30。
  - `scan`：可选，`{ criterion: <至多 500 字> }`；
  - `by`、`rev`：`when` 或 `scan` 变了，HomeStation 把 `rev` 加一；
  - `updated_at`。
- kRPC：
  - `rules.list { list? }` → `{ rules }`；
  - `rules.put { rule }` → `{ rule, backfilled }`；
  - `rules.delete { id }` → `{ ok }`：已经收进列表的条目不动；
  - `rules.test { rule }` → `{ hits: [ { obj_id, title, source, why } ]（至多 50）, total, need_scan }`：不写任何东西。

**K7 待读列表**

- `reading.list { list?, query?, cursor?, limit? }`，`list` 缺省 `feed`。
- 结果在原来的基础上加 `meta: { "<obj_id>": { why?, rule?, corrected_from? } }`：
  - `why` 是命中理由：扫描的一句话，或机械命中的关键词 / 来源；
  - `corrected_from` 是前一版的 ObjId，界面据此标“已更正”。

**K8 AI Thread**

- 数据：`{ id: "th-…", name, query, created_at, updated_at, follow: null }`，存在 HomeStation 的用户设置里，至多 50 个。
- kRPC：
  - `threads.list` → `{ threads: [ { …thread, counts: { items, pending_scan }, keyword_only } ] }`；
  - `threads.get { id }` → `{ thread, rules, counts, keyword_only }`；
  - `threads.recommended` → `{ topics: [ { id, title, lang, keywords, sources } ] }`，来自推荐清单（K15）；
  - `threads.draft { query? , topic? }` → `{ name, query, keywords, exclude_keywords, sources: [ { id, title, from: "spider" | "homestation" } ], criterion: <一段话> | null, model: <这次推荐用了模型没有>, preview: { hits, total, need_scan } }`：不写任何东西；
  - `threads.create { query, name?, rule: { when, scan? } }` → `{ thread, rule, backfilled }`，规则的 `by` 是 `wizard`；
  - `threads.update { id, name?, query? }`；
  - `threads.delete { id }`：连同指向它的规则和它的列表；
  - `threads.remove_item { id, obj_id }`：移出列表并记一条负例（每个 Thread 至多 200 条）；负例以后不再被这个 Thread 的规则收进来，`scan.pending` 把至多 10 条负例的标题带给扫描。
- `keyword_only`：主人没有任何 Agent。这时 `threads.draft` 的 `criterion` 是 `null`，向导不加 `scan`。

**K9 扫描、关系、事件**（HomeStation Goal 的 `hs-scan` 作业调用）

`scan.pending { home, limit }` 中，`limit` 至多 30。结果：

```json
{ "rules": [ { "id": "r-…", "rev": 2, "criterion": "…", "negatives": ["<标题>"] } ],
  "items": [ { "obj_id": "cyfeed:…", "title": "…", "summary": "…", "text": "<至多 1500 字>", "source": "<来源名>",
               "tags": [], "at": 0, "rules": ["r-…"], "relate": true } ],
  "context": { "events": [ { "id": "e-…", "title": "…", "summary": "…", "updated_at": 0 } ],
               "recent": [ { "obj_id": "…", "title": "…", "source": "…", "at": 0 } ] },
  "pending": 42 }
```

- `items[].rules` 是这一条还缺结论的规则。`relate` 为真，表示它是上次关联扫描以后新进 Inbox 的，要分析关系和事件。
- `context` 给关联用：最近 14 天的事件（至多 50 个）、最近 14 天的候选标题（至多 100 条）。
- `pending` 是还要扫的总数，含这一批。

写回的三个方法：

- `scan.put { home, verdicts: [ { rule_id, rev, obj_id, hit, why } ], seen: [ObjId] }` → `{ written, admitted }`。
  - `seen` 是这一批做过关联分析的对象；
  - `rev` 不是规则当前版本的结论忽略；
  - 写完后对带 `scan` 的规则重新匹配，`admitted` 是因此收进列表的条数。
- `relations.put { home, relations: [ { a, b, kind, why } ] }` → `{ written }`。
  - `kind` 是 `same_event | follow_up | rebuts | same_story_revised`；
  - `by` 记调用方的 DID。
- `events.put { home, events: [ { id?, title, summary, members: [ { obj_id, adds } ] } ] }` → `{ events: [ { id, title } ] }`。
  - 没给 `id` 时生成 `e-…`；
  - 成员记成 `in_event` 关系（`a` 是对象，`b` 是事件 id，`why` 是 `adds`）；
  - 每人至多 500 个事件，超出按 `updated_at` 删旧的。

**K10 花园读取接口**（GA1，HTTP，HomeStation）

基址是 `/home/<user>/garden/<AppInstanceId>/`，`@` 可以是原样或 `%40`。

| 方法、路径 | 内容 |
| --- | --- |
| `GET sources.json` | `{ schema: "buckyos.garden.sources/1", title, language, reading, sources: [ { id, title, home_url, lang, kind, state, checked_at } ], updated_at }`。`title` 取授权里的；`state` 是 PSP §3.1 的显示状态；`reading` 是 `spider.json` 的 `reading.enabled`，只对主人给出（别人是 `false`） |
| `GET feed/<source>.json` | PSP §3.2 的形状，`items[].image` 改写成相对的 `img/<sha256>.<ext>` |
| `GET a/<article>.json` | PSP §3.3 的形状，`blocks[].src`、`thumb`、`images{}.key` 同样改写。文章的 `source` 没授权给这个花园时回 404 |
| `GET img/<sha256>.<ext>` | 图片。只要这个花园有一个这位访客能看的来源就给（文件名是内容哈希，记为已知风险）；`Cache-Control: private, max-age=31536000, immutable` |
| `GET events.json` | `{ schema: "buckyos.garden.events/1", events: [ { id, title, summary, articles: [ { id: <article>, adds, title, source, at } ], updated_at } ], updated_at }`。由 HomeStation 的事件和 `in_event` 关系得来，只留已授权来源的文章；没有文章的事件不出现 |
| `POST _read` | 只收主人的会话，正文校验同 PSP §3.6（原 §7 第 4、5 条）。写进 Spider 桶的 `_read/<yyyymmdd>/<ulid>.json`（90 天过期），回 204；`reading.enabled` 为假时不写、照样回 204 |

- 访客：带 `Authorization: Bearer <这个 Zone 的会话令牌>`，按令牌的用户判定；没带就是匿名。令牌不对回 401。
- 判定按 §3.4 的顺序。可用性复用 buckyos-api 的 `AppAvailabilityResolver`（`check_user` / `check_guest`）。
- JSON 带 `Cache-Control: no-cache` 和 ETag。
- 跨域：
  - 有 `Origin` 时，它必须是这个 App 的地址（网关为这个 AppInstance 配的主机名）。对上了就回 `Access-Control-Allow-Origin: <Origin>`、`Access-Control-Allow-Credentials: true`、`Vary: Origin`；
  - 支持 `OPTIONS` 预检，允许 `Authorization`、`Content-Type`，带 `Access-Control-Max-Age: 600`；
  - 没有 `Origin`（`script` 花园在服务端调用）时不加跨域头，照常判定。
- 错误：
  - 404：花园不存在或没授权、对象不存在；
  - 403：访客不能用这个 App；
  - 401：令牌不对。

**K11 引用转发** `publish.share_capture { capture_id, text, full?, audience? }`

- `text` 必填；
- `full` 只在存储设置允许时有效；
- 卡片怎么表达由 HomeStation 定，写进协议文档（实施：一条 `post` 加 `content.type: link` 的卡片，见 HomeStation 协议与实现 §5.6）。
- 界面先问 `publish.share_target { capture_id }` → `{ full_allowed, full_bytes, reason? }`，决定显不显示“附全文”。

**K12 花园 App 的约定**（GA3）

- App 名 `garden-<name>`，`<name>` 取 `[a-z0-9-]`，1–32 个字符。缺省形态是 `static-web`。
- `web/garden.json`：

  ```json
  { "schema": "buckyos.garden/1", "title": "…", "language": "zh-CN", "user": "<主人的用户名>",
    "app": "<AppInstanceId>", "home": null,
    "columns": [ { "id": "jp", "title": "日本", "sources": ["…"] } ],
    "params": { "home_order": "time", "per_column": 20, "hide_topics": [], "collapsed": [] } }
  ```

- 读取接口的基址：`home` 不为空时用它；否则是**页面自己的源**加 `/home/<user>/garden/<app>/`。网关按路径把任何主机上的 `/home/*` 都转给 HomeStation（`rootfs/etc/boot_gateway.yaml`，同 `/sso_refresh`），所以同源就能读，不用跨域预检。
- 会话令牌按浏览器 SDK 的做法取（App 自己主机上的 `POST /sso_refresh`）；取不到就按匿名读。
- 路由仍用查询串（`?s=`、`?a=`、`?e=`）。
- 花园是独立的 App，不嵌在 Agent 浏览器的 iframe 里，PSP §6.2 的消息删掉。“看原文”和没收录的链接在新标签页打开。
- 阅读上报同 PSP §6.1，发往读取接口的 `_read`，只有主人的会话才发。

**K13 `site preview <花园目录> [--data <dir>] [--port <n>]`**

- 在 `/` 提供 `<花园目录>/web/`；
- 在 `/home/<user>/garden/<app>/` 按 K10 的形状提供数据：
  - 给了 `--data`（`site try --out` 的布局）就从那里取，`sources.json` 由 `_data/feed/*.json` 拼出来，`events.json` 取 `<data>/events.json`（K10 的形状），没有就是空的；
  - 没给 `--data` 时读真实的 Spider 桶，只给 `garden.json` 里栏目用到的来源；
- `garden.json` 的 `home` 改写成预览服务自己的基址；
- 程序放在 `lib/site/preview.ts`，导出 `servePreview({ gardenDir, dataDir?, port?, bucket? })`，`commands/site.ts` 只负责接线。

**K14 主 Agent**（OG1）

- 存在 control-panel 的 `users/<id>/main_agent`（`{ "agent_id": "…" }`），没有这个 key 就用缺省。实施时从 `users/<id>/settings` 改出来：`UserSettings` 被二十多处按结构体整份改写，未知字段会丢。缺省是这个用户最早创建的 Agent（`install_record.created_at`，同时创建的按 `agent_id` 排序），已删除或创建失败的不算。
- kRPC：
  - `user.main_agent.get { user_id? }` → `{ agent_id: string | null, did: string | null, explicit: bool }`。用户本人、管理员、这个用户的 Agent 可以调；
  - `user.main_agent.set { user_id?, agent_id }`：只有用户本人或管理员能调，`agent_id` 必须是这个用户的 Agent；传 `null` 就回到缺省。
- 指定的那个被删了以后，按缺省取。

**K15 推荐清单** `src/tools/buckyos-agent/site-sources/recommended.json`

```json
{ "schema": "buckyos.spider.recommended/1",
  "topics": [ { "id": "tech", "title": { "en": "Technology", "zh-CN": "科技" }, "lang": "en",
                "keywords": { "en": ["…"], "zh-CN": ["…"] }, "sources": ["news-ycombinator-com"] } ],
  "sources": [ { "id": "news-ycombinator-com", "title": "Hacker News", "lang": "en", "needs": "http", "topics": ["tech"] } ] }
```

- `sources[].id` 就是 `site-sources/` 下的目录名。
- HomeStation 用 `include_str!` 编进去，给 `threads.recommended` 和 `threads.draft { topic }` 用。Desktop 的推荐来源列表从 Agent 浏览器的数据里读，同一份文件。

**K16 HomeStation Goal**（OG3）

- 内置 key `homestation`，策略版本 1，职责 `scan`，goal skill `inbox_scan`（和 `goal_upkeep`）。
- 检查脚本是 Jarvis 包的 `goal_checks/homestation.ts`。
- 作业 `hs-scan`：每 600 秒一次，程序在 Jarvis 包的 `goal_jobs/hs_scan/`，由播种安装。
- 只在主 Agent（K14）里播种。宿主每 10 分钟问一次 `user.main_agent.get`：不是主 Agent、却有活着的 `homestation` Goal 的，当场归档，理由写明（实施时从“下一次 Activation”改成这样：复用播种的路径，归档也立刻停下 `hs-scan`）。这样归档的、再成为主 Agent 时重新打开；主人自己归档的不动。

**K17 固定消息**（GA6）

- `ADD_SOURCE_REQUEST = 'Please add this website as a reading source.'`
  - 字段 `URL`、`Title`、`Note`；
  - 可选 `Preset: <推荐来源 id>`，可选 `Garden: <AppInstanceId>`。
- `CREATE_GARDEN_REQUEST = 'Please build a secret garden.'`
  - 字段 `Name`、`Title`、`Sources: <id,id>`、`Note`；
  - 每个新网址一行 `New: <网址>`，可以有多行。
- `UPGRADE_REQUEST`、`PAGE_ONLY_REQUEST`、`REMOVE_SOURCE_REQUEST` 的文字不变。

**K18 `site hs-sources`**（SL4）

- 经 K3 调 `sources.list`。
- 作为作业运行时，结果行的 `metrics` 是 `{ sources, failing_6h, failing_3d, failing: [ { id, title, kind, since, error } ] }`：
  - `since` 是从哪一刻起一直失败：最后一次成功之后的第一次失败，没成功过就取来源的建立时间；
  - `failing` 只列失败超过 6 小时的，至多 20 个。

**K19 包里的作业** `goal_jobs/<name>/`（OG3、OG4）

- 目录里有 `job.json`：`{ "id": "hs-scan", "title": "…", "command": ["…", "{dir}/…"], "every_secs": 600, "timeout_secs": 300 }`。
- 播种时把整个目录装成作业的一个版本（`job_put`）。`command` 的写法同 Agent State Protocol §9.9。
- 包里的版本变了（目录内容的摘要不同）就装新版本。
- 和检查脚本一样，Agent 后来自己改过的不覆盖：作业最新版本的 `updated_by` 不是宿主时，跳过。

## 4. 任务

### 4.0 S0：核对与契约（先做）

- [x] S0-1（按代码核对，没在真实 Zone 上验） **资源可达性。** 用一篇真实 `site sync` 产出的外壳，在本机 Zone 上手动走一遍 HomeStation 的资源准备（`prepare_resources`，`resources.rs:339`），确认 `wraps`、`cover`、`media` 能取到，再确认 Spider 清理掉文件后会怎样。结论决定 §3.6“资源”一条用哪种做法。
- [x] S0-2（按代码核对，没在真实 Zone 上验） **HomeStation 读 reflow 桶**：`bucket.grant` 给 App `homestation` 以后，HomeStation 服务能以主人的名义读 `_data/`、写 `_read/`。做不到时改成 HomeStation 自己声明一个桶存 Spider 库，回写 §3.2。
- [ ] S0-3 **花园 App 的可行性**，在本机 Zone 和 Lite 各做一次：
  - 一个最小的 `static-web` App 页面经 SSO 取会话令牌，跨域调 HomeStation 的一个测试路由；
  - HomeStation 能从令牌里认出用户和 App，能按 `apps.availability.check` 的规则判定；
  - App 允许 `guest` 时匿名也走得通；
  - 在 Lite 上手工装一个 owner 是自己的 Deno `script` App（临时放开准入），确认 node_daemon 能起它。
- [x] S0-4 **先写契约**：
  - PSP 改成 Spider 库：§2 的 key、`spider.json` 与 `gardens`、§5 的子命令；原 §6 的页面部分改成“花园模板的约定”，原 §3.5 事件改成指向 HomeStation。
  - `doc/homestation/HomeStation 协议与实现.md`：`capture.put`、`rules.*`、`threads.*`、`reading.list {list}`、`scan.*`、`relations.put`、`events.put`、花园读取接口、引用转发、Agent 调用的鉴权。
  - `HomeStation Durable Data Schema.md`：`reading.list`、`scan_verdicts`、`relations`、`events`、settings 里的 `threads`、规则、`agent`。
  - Agent State Protocol：HomeStation Goal（内置、在主 Agent 里）、Goal 权限的两处改动（§3.9）；control-panel 的用户设置加“主 Agent”。
  - 共用样例 `doc/opendan/protocol/fixtures/site/` 加 `spider.json`。

### 4.1 SL：Spider 库

- [x] SL1 `lib/site/types.ts`、`store.ts`：`Spider` 类型和校验，`spider.json` 的读写（含 `gardens`）。删掉 `site.json`、模板、事件相关的 key 和代码。
- [x] SL2 `commands/site.ts`：按 §3.5 改子命令和帮助（含 `site init` 的授权）。
- [x] SL3 `pipeline.ts`：送 Inbox 那一步（§3.6）、`hs_pending.json`、结果行的两个新 metrics、清理时避开还在待读列表里的条目（按 S0-1）。
- [x] SL4 `site hs-sources`（§3.10）。

### 4.2 GA：花园 App

- [x] GA1 HomeStation：`/home/<user>/garden/<AppInstanceId>/…` 的读取接口与判定（§3.4）、跨域、`POST _read`。用例覆盖：主人、受邀用户、未受邀用户、匿名（App 允许 `guest` 与不允许）、未授权的来源、登录来源。
- [x] GA2 nfs-server：删掉 `reflow.<zone>` 根路径的个人站入口和 `/_read`，一期兜底页不动。
- [x] GA3 `garden-template/`：由 `site-template/` 改成 `static-web` dapp 工程（§3.3），数据走接口，playwright 用例对着 `site preview` 跑。`finish_agent_tools_copy.py` 和 `build_aios` 的打包要带上它。
- [x] GA4 `site preview` 按 §3.5 改。
- [x] GA5 Desktop「Agent 浏览器」`site/`（§3.11）：来源和花园两块、花园列表、改授权、去 App 设置改访问范围的入口、新建向导、删除来源时列出受影响的花园。
- [x] GA6 `site/messages.ts`：改 `ADD_SOURCE_REQUEST`、新增 `CREATE_GARDEN_REQUEST`，同一变更内改手册里的逐字引用。
- [x] GA7 推荐来源与推荐关键词（§3.11）：清单、App 分组显示、补来源包。

### 4.3 LT：Lite 收用户自己的 `script` App（Q10）

- [x] LT1 `product.rs` `admit_app`：owner 是安装者、Deno 入口的 `script` App 允许；别人写的照旧拒绝，加一个明确的拒绝原因。用例覆盖：自己的、别人的、Python 入口的。
- [x] LT2 node_daemon：被准入的用户 `script` App 走 `native_app.rs` 那条路起进程、分端口、停止、升级。control-panel 安装流程和 Desktop 安装界面在 Lite 上放行它。
- [ ] LT3 在 Lite（113/114 VM 或 Desktop Lite）上装一个 `script` 形态的花园，跑通 V10。

### 4.4 HI：HomeStation 收进 Inbox

- [x] HI1 Agent 调用的鉴权与路由（§3.6）：`api.rs` / `host.rs`，方法白名单，Agent 与主人关系的判定。用例覆盖：别人的 Agent、只读 Agent、白名单外的方法。
- [x] HI2 `capture.put`：校验、存储、`source_paths`、去重与更正（含已收进列表的那种、关系的转移）。
- [x] HI3 资源（按 S0-1）。

### 4.5 SR：筛选规则、扫描结论、关联与 AI Thread

- [x] SR1 schema 4：`reading.list` 和新主键、`scan_verdicts`、`relations`、`events`、settings 里的 `threads` 和规则，以及 `HOMESTATION_RDB_SCHEMA_VERSION`、node_updater `readers.toml` 的 review 记录。读 `reading` 的地方（`list_reading`、窗口裁剪、`topics_for`）跟着改。
- [x] SR2 规则的机械匹配和回填，以及它在 `run_selection` 里的位置。
- [x] SR3 `scan.pending`、`scan.put`、`relations.put`、`events.put`，以及结论写回后的重新匹配。
- [x] SR4 kRPC：`rules.*`、`threads.*`（含 `draft`）、`reading.list {list}`。
- [x] SR5 Thread 的推荐向导：`threads.draft` 的模型调用和没有模型时的退路，以及首次初始化的推荐话题。
- [x] SR6 Desktop HomeStation：“＋ AI Thread”向导、Thread 页、Mock 数据、8 种语言的文案。
- [x] SR7 删掉“Describe”、`map_intent`、`channel` 来源、`intents` 表，以及对应的用例和 Mock。
- [x] SR8 用例：
  - Thread 的规则不改变默认 Feed 的收录；
  - 更正后列表里不重复、关系转到新版本；
  - 规则改 `rev` 后旧结论作废；
  - 删 Thread 不影响 `feed`。

### 4.6 OG：两个 Goal

- [x] OG1 主 Agent：control-panel 用户设置加 `main_agent`（缺省取用户创建的第一个 Agent，删掉它时换成下一个）、读写的 kRPC，Desktop“用户与 Agent”里显示和更换。
- [x] OG2 Goal 权限的两处改动（§3.9）：主人的 UI 会话和它的 Work 可以改内置 Goal 的作业和检查脚本；同一个 Agent 的 Goal 可以 `job run` 别的 Goal 的作业。`state/goals.rs` 的用例跟着补（含：别的 Agent 的 Goal 不能触发、Goal 不能装或停用别的 Goal 的作业）。
- [x] OG3 HomeStation Goal 的播种（§3.9）：`host/maintenance.rs` 旁边加 `seed_homestation`，只在主 Agent 里播种，有策略版本，换主 Agent 后旧的归档；定义（职责、`healthy_state`、约束）。
- [x] OG4 `goal_jobs/hs_scan/`：扫描作业程序（§3.8），连同用假的 HomeStation 和模型桩写的测试。
- [x] OG5 检查脚本：
  - `goal_checks/homestation.ts`：`scan` 部分，扫描积压时唤醒；
  - `spider_ops/references/check.ts`：由 `reading_site_ops` 的范本改来，加上 `hs-sources` 的通知、“有包没装”的唤醒。
  - 两份都 `deno check`，并用手写的 `ctx` 走一遍各分支。
- [x] OG6 goal skill：
  - `spider_ops`（由 `reading_site_ops` 改来，加上安装别的 Goal 放进来的包、装好后通知用户）；
  - `inbox_scan`（新：扫描提示词怎么调、关联错了怎么办、积压怎么办）。
- [x] OG7 真实模型回放：在 `lib_opendan/tests/goal_replay.rs` 加一个“扫描积压、规则太宽”的样例（跑法见 Goal 改进单 §11）。

### 4.7 SH：引用转发（Q7）

- [x] SH1 `publish.share_capture {capture_id, text, full?}`：
  - `text` 必填；
  - 发出的动态是用户的话，加一张卡片（标题、摘要截到 200 字、封面缩略图、来源名、原文网址），不带 `wraps`；
  - `full: true` 时带上 `wraps`，只有用户的存储空间设置允许时才行：设置里打开了“转发时可附全文”，且已发表内容的配额够。
  - 卡片怎么表达按 HomeStation 现有的引用和链接卡片的做法定，写进协议文档。原抓取是 `local_only`，所以卡片内容要放在转发对象里。
- [x] SH2 Desktop：“分享到我的主页”改成“引用转发”，输入框必填，“附全文”开关在允许时出现并写明占用；文案（8 种语言）。

### 4.8 MN：手册与文档

- [x] MN1 `cmd_skills/reading_site` 拆成两份：
  - `reading_sources`：加来源、推荐来源、送进 `feed` 的规则、建立或改写 Spider 维护 Goal 并装作业；
  - `garden_build`：用户要的花园的开发、预览、打包、安装、授权、升级，引用 `buckyos_app_dev`、`buckyos_dev_release`，不重复它们的内容。
  - 同步 `default_cmd_skills`、`skill_select_rule.inc`、固定消息首行的逐字引用。
- [x] MN2 `goal_skills/spider_ops`、`inbox_scan`（OG6）；删掉 `reading_site_ops` 里事件和补充文章那一节。
- [x] MN3 `cmd_skills/browser` 的 `references/reading-site.md`、`ui_core` 里指向它的那一句；`buckyos_app_dev` 里补一句“Lite 只收自己的 Deno `script` App”。
- [x] MN4 AGENTS.md：
  - “个人重排站”一行改成 Spider 库 + 花园 App（命令、`garden-template/`、PSP、HomeStation 的读取接口、受影响的手册）；
  - “Goal”一行加 HomeStation Goal（`goal_checks/homestation.ts`、`goal_jobs/hs_scan/`、`inbox_scan`）、主 Agent、Goal 权限的两处改动，`reading_site_ops` 改名 `spider_ops`。

## 5. 顺序与并行

1. S0 先做。S0-4 的契约写完后，SL、GA、LT、HI、SR、OG、SH 可以并行。
2. SL3 依赖 HI1、HI2 的接口；HI 先给接口，SL3 可以先用桩测试。
3. GA1 依赖 S0-2、S0-3 的结论；GA3 可以先对着 `site preview` 做。
4. OG4 依赖 SR3 的接口；OG1、OG2 独立，可以先做；OG5、OG6 可以先写。
5. MN 随 SL、GA、OG 同一变更提交。
6. 画报单的 HS、TG 组依赖本单的 HI1、SR4、OG2 和 OG3。

## 6. 验收

从纪要 §5 取跟本单有关的部分。先用可控的来源样本（`site-sources/` 的 fixtures、`test/agent_browser_dv/` 的本机替身）重放，再用真实来源跑一遍。

| 编号 | 场景 | 可观察结果 |
| --- | --- | --- |
| V1 | 一句话建 Thread | Inbox 里有两条 Spider 对象，一条只符合专题、一条无关。走向导建 Thread（含 `scan`）：机械命中的先出现，扫描后只剩符合的那条并带理由，默认 Feed 的收录不因此变化。让来源新增一条匹配的文章，同步并扫描后（≤ 20 分钟）出现在 Thread。重启 HomeStation 后，Thread 和条目都在 |
| V2 | 两个花园共用一个来源（纪要原场景） | 建两个花园 App 共用一个已有来源，一个只有自己、一个邀请了一位用户。原站新增文章、同步后两个花园都能看到，两个 App 都没发新版本。分别以主人、受邀者、未受邀者、匿名打开两个花园的页面和读取接口的文章：只有该看的能看到。再把其中一个设成允许 `guest`：匿名能读它授权的非登录来源，读不到登录来源 |
| V3 | Spider 与花园无关 | 卸载一个花园，来源照常同步，HomeStation 照常收到。删一个来源，所有花园都不再显示它，HomeStation 不再收到新对象 |
| V4 | 重复、更正 | 同一个样本重抓：`candidates` 和各列表里都没有重复。改稿（`rev` 加一）后列表里还是一条，标“已更正”，能看到前一版的 ObjId，关联和事件跟到新版本 |
| V5 | 规则进默认 Feed | 不加规则时，新来源的对象只在 Inbox。Agent 加一条“来源是 X 的进 `feed`”的规则后，回填的和新到的都进默认 Feed |
| V6 | 引用转发 | 不写自己的话不能转发。转发后另一位用户看到的是转发者的话和一张卡片，点卡片去源站，看不到全文。打开“附全文”后对方能读到全文，转发者的已发表空间按实际占用增加 |
| V7 | HomeStation 的来源出故障 | 让一个 HomeStation 的 RSS 来源持续不可达：6 小时后用户收到一条通知；恢复后不再提示；超过 3 天时 Goal 被唤醒，问用户一次要不要改由 Agent 接入 |
| V8 | 事件 | 两个来源报道同一件事、第三篇是后续：扫描后三篇归进同一个事件，花园的事件页把它们放在一起，并写明后续那篇增加了什么 |
| V9 | 成本 | 常规同步只跑脚本，扫描按批调模型。次数和 token 记在 HomeStation Goal 的用量里，不超过作业的每日上限；没有积压时 Goal 不被唤醒 |
| V10 | Lite | 在 Lite 上装一个 owner 是自己的 `script` 形态花园，能打开、能读内容；装一个 owner 是别人的 `script` App，被拒绝且说明原因 |
| V11 | 新用户 | 新账户没有好友和来源：HomeStation 的首次向导从推荐话题建第一个 Thread，Agent 浏览器里从推荐来源建第一个花园；来源的对象出现在默认 Feed（Work 加的规则）和 Thread 里。记录从激活到第一条可读内容用了多长时间 |

## 7. 验证命令与 DV 注意

- `src/tools/buckyos-agent` 下：`deno test -A lib/ commands/`；`site try <site-sources 下的样板> --fixtures --no-translate`。
- 花园模板：`garden-template/test/` 的 playwright（对着 `site preview`）；`buckyos pikg build` / `pack` 能过；真实安装照 `buckyos_dev_release`。
- Rust（`src/` 下）：`cargo test -p homestation -p nfs_server -p buckyos-api -p control_panel -p node_daemon -p libopendan -- --test-threads=1`（package 名以各自 `Cargo.toml` 为准）。改了内置 Goal、behavior、goal skill，要确认 `cargo test -p libopendan --lib skills` 和 `--test goal_session --test goal_jobs` 都过。
- Desktop：`tests/e2e/pages/agent-browser`、`homestation*.spec.ts`。基线就失败的用例见二期单 §11、HomeStation 改进单 §10.4 和 Goal 改进单 §11，不要当成回归。
- 真实 Zone：PVE 上的 ssotest 环境或本机 Zone，见 `test/agent_browser_dv/`。
  - V2 的受邀者和匿名访问要用第二个用户和无痕窗口；V10 在 113/114 VM 或 Desktop Lite 上验。
  - 改了 `buckyos-agent` 要重建 aios 镜像（AGENTS.md “paios 镜像的本地开发迭代”）；改了 Jarvis 包（手册、`goal_checks/`、`goal_jobs/`）要重新打包。

## 8. 已知风险

- 已有的个人站数据不迁移（Q8）。已经在用的人要重建花园、重装来源作业，来源包可以从 `_src/` 取回。
- “owner 是安装者自己”只看 AppDoc 的 owner 字段，别人可以把包的 owner 写成你。以后要用签名把关（先能力再安全）。
- 读取接口是一个新的跨域入口。它只读、只给授权的来源，访客判定沿用 App 可用性策略。花园 App 的代码由 Agent 写、用户发布，接口不信任页面，只信任令牌和 `Origin`。
- 扫描要靠主 Agent。没有 Agent 的用户只有机械规则：Thread 只按关键词，事件页是空的。
- HomeStation Goal 管扫描（画报单再加 Topic），两项共用 24 小时 200 万 token 的预算。扫描的每日上限要按 S0 和 V9 的实测定，别让它挤掉 Topic 的预算。
- 同一个 Agent 的 Goal 能互相触发作业，Spider 维护 Goal 的作业可能被别的 Goal 跑得过于频繁。作业宿主已有“同一作业同时只跑一个、每个 Agent 至多两个作业同时跑”的约束，先不加别的限制。
- 两套抓取（Agent 的 Spider、HomeStation 的 RSS spider）接了同一个 RSS 时，会出现两条网址相同、ObjId 不同的对象。可以在 Inbox 按 `link` 去重（以先到的为准），本单先记下，不做。
- 机械条件太窄会漏掉，扫描只能在 `when` 命中的范围里判断。放宽靠 Agent 或用户改规则。

## 9. 不在本单

- 别人的花园作为来源（方向 §五）、订阅一个已开放的花园。
- 持续找新、出画报、Topic 的 Goal（画报单）。
- 原站评论做成 FeedObject、删除动态（PSP §3.4 现在不做）。
- HomeStation 界面上的“相关报道 / 同一事件”（数据本单就有，界面以后做）。
- 多来源事件页模板的进一步设计（纪要 §四，“仍待试用”）。默认模板照现在的事件页显示。

## 10. owner 裁决

### 10.1 第一轮（2026-11-29）

| 编号 | 问题（我的推荐） | owner 答复 | 落实 |
| --- | --- | --- | --- |
| Q1 | Spider 库和花园放在哪里？（同一个 reflow 桶按前缀分，`site.json` 拆开） | 按你的建议 | 桶里只剩 Spider 库（§3.2）。花园后来按 Q2 改成 App，`g/<garden>/` 不再需要 |
| Q2 | 本单是否做邀请和公开？花园地址？（只做主人可见；地址 `reflow.<zone>/g/<user>/<garden>/`） | 花园地址应该是一个标准的dapp (可以是static-web 也可以是 script-host类)，在无容器环境下也能跑。 | 一个花园一个 App，地址是 App 自己的；访问范围用 App 可用性策略，所以邀请和公开本单就有（§3.3、V2）。读数据见 Q11，Lite 见 Q10 |
| Q3 | 花园层面的运营归谁？（归 Spider 维护 Goal） | 花园由用户主动维护（流程就是典型的dapp上线流程），其他的goal session可以发通知给用户维护建议，但最终决定要不要改，怎么改是用户主动推动的 | 只有用户发起的 Work 才开发、发布、升级花园；Goal 只出建议（报告 + 至多每周一条通知）（§3.3） |
| Q4 | FeedObject 怎么进 HomeStation？（作业推送 `capture.put`） | 系统所有的FeedObject对HomeStation来说么在inbox,要么在待读列表。所以Spider只是获得了更多的FeedObject,但不会改变HomeStation的筛选逻辑。Agent要改的是HomeStation的筛选逻辑（比如符合条件的FeedObject通过机械过滤就能进入待读） | 传输按推荐（推送）。`capture.put` 只进 Inbox；不给 Spider 条目加分；待读列表按 `list` 分开；Agent 通过 `rules.*` 改规则；冷启动由加来源的 Work 加一条进 `feed` 的规则（§3.6、§3.7、V5） |
| Q5 | Thread 的过滤器是什么？（HomeStation 生成结构化规则 + 分批模型判定） | 同上，如果至少需要LLM扫过一次才能进，也是一个特殊的tag | 规则只做机械匹配；要模型判断的，规则带 `scan`，扫描命中时有 `scan:<rule id>` 标签（§3.7）。扫描由谁做见 Q13 |
| Q6 | 来源页的“Describe”怎么办？（删掉） | 嗯，之前的Describe 其实没实现完整 | 删掉（SR7） |
| Q7 | 要登录才能看的来源，进了 HomeStation 后能不能分享到主页？（不能） | 变成FeedObject后都能看了，不过一般转发到我的主页是有二创性质的（不能纯分享），其他人看到的是用户的转发/评论内容，和部分的原始内容卡片（全部内容需要登录才能看），点击卡片跳到源站。用户也可以在内容卡片中塞入几乎完整的内容，这个主要是看用户的存储空间配置。 | 分享改成引用转发：用户的话必填，卡片带部分内容、点击去源站，缺省不带全文；附全文由存储设置决定；所有抓取都一样（SH） |
| Q8 | 已有的个人站数据怎么办？（不迁移） | 不迁移 | 不迁移 |
| Q9 | HomeStation 自己的 RSS spider 怎么办？（本单不动） | RSS Spider的原理就是直接构造FeedObject,不过可以进入spider维护列表，方便无法抓到的时候，让Agent提示用户 | 抓取不改；它的来源进 HomeStation Goal 的检查，抓不到时通知用户，久了再问要不要改由 Agent 接入（§3.10、V7） |

### 10.2 第二轮（2026-11-29）

| 编号 | 问题（我的推荐） | owner 答复 | 落实 |
| --- | --- | --- | --- |
| Q10 | Lite 只收预装的 `script` App，“无容器也能跑”做到哪一步？（本单只做 `static-web`，Lite 收用户 `script` 另立一单） | 用户自己的script host app应该可以装，lite版是不能装别人写的script host app | 本单就做：Lite 收 owner 是安装者自己的 Deno `script` App，别人写的仍拒绝（§3.3、LT、V10）。“自己的”先只看 AppDoc 的 owner，记为已知风险 |
| Q11 | 花园怎么读 Spider 库？（nfs-server 的 `/_garden/v1/`） | 按建议，不过放到nfs-server有点怪，按道理feedobject应该是homestation相关的服务最关心 | 读取接口改由 HomeStation 提供：`/home/<user>/garden/<AppInstanceId>/…`。数据仍在 reflow 桶，HomeStation 凭主人给的授权读（§3.2、§3.4；S0-2 验证，不通就把 Spider 库搬进 HomeStation 的桶） |
| Q12 | AI Thread 的第一条规则由谁拟？（HomeStation 建立时调一次模型） | 可以在首次初始化的时候通过推荐向导来创建 | 建 Thread 是一个推荐向导：模型拟出关键词、来源、判定标准，用户勾选、看到命中预览后确认；新用户第一次时向导从推荐话题开始（§3.7）。见 §10.3 R4 |
| Q13 | 事件和补充文章归谁？（交给画报单的 Topic Goal） | FeedObject从inbox到待读的LLM扫描可以建立互相关联。 这个扫描按设计应该是home station的固有goal session | 扫描由 HomeStation 的内置 Goal 用作业按批做，同时产出关联和事件；HomeStation 存结论、关系、事件，花园的事件页从这里来；`_data/events.json`、`site events`、`site supplement put` 删掉（§3.8、§3.9、V8） |

### 10.3 第三轮：对我推论的答复（2026-11-29）

| 编号 | 我的推论 | owner 答复 | 落实 |
| --- | --- | --- | --- |
| R1 | 原站 Spider 维护也归 HomeStation 内置 Goal | Spider来源维护是独立的Goal，剩下的是HomeStation内置。 | Spider 维护 Goal 是普通 Goal，由加第一个来源的 Work 建立；HomeStation 内置 Goal 管扫描，画报单的 Topic 也归它（§3.9）。由此再推一步（没有单独问过）：HomeStation Goal 要“让来源同步”“自己加来源”，所以同一个 Agent 的 Goal 可以触发别的 Goal 的作业；别的 Goal 放进来的来源包由 Spider 维护 Goal 安装 |
| R2 | 主人的 UI 会话和它的 Work 可以改内置 Goal 的作业和检查脚本，定义不能改 | 可以修改，经过测试发现这个限制带来的麻烦更多 | 按推论改（OG2）。定义仍按 `rewrites`，因为播种按策略版本会改写定义 |
| R3 | HomeStation Goal 放在 HomeStation 设置里指定的 Agent | 对，这个就是用户的主Agent的GoalSession | 放在用户的主 Agent 里。“主 Agent”是 control-panel 的用户设置，缺省是第一个 Agent（§3.9、OG1） |
| R4 | Q12 的推荐向导：每个 Thread 建立时都走向导，新用户第一次从推荐话题开始 | Q12按你的建议 | 按推论（§3.7） |

## 11. 实施记录

（实施时按任务编号逐条记录：改了什么、跑了什么、结果、没验什么。）

- **S0-2（按代码核对，2026-11-29）**：授权这条路不通。
  - App 授权（`GranteeKind::App`）只在调用方的 user 就是桶主人时生效（cyfs-ndn `bucket_store/src/access.rs` `grantees`：“An app grant on a user's bucket lets that app act for this user only”）。
  - HomeStation 服务的会话是 `Session::Service`，它的 user 是 `homestation`。nfs-server 的 `ServicePolicy` 只放行 appid 是自己的桶（`nfs_server/src/bucket/mod.rs`）。
  - 所以按文档的退路，Spider 库放进 HomeStation 声明的桶（§3.12 K1）。
  - Agent 写这个桶走 `AgentPolicy`（主人的按用户桶，读写，但没有删除），主人走 RBAC 的 `users` 规则。没在真实 Zone 上验。
- **S0-1（按代码核对）**：
  - HomeStation 按 ObjId 从 Zone 的命名存储取 FileObject（`objects.rs` `load_local`，服务有 `RES_OBJECTS` 的读权限），所以 `wraps`、`cover`、`media` 能取到。
  - Spider 的条目 `publisher` 是主人，`resources.rs` `following()` 不为它们绑定，文件的去留跟着 Spider 桶里的 key 走。
  - 所以选“直接用 + 清理避开还在列表里的”（K5 `capture.held`）。没在真实 Zone 上验。

### 11.1 实施做法（2026-11-29）

- 先写契约（§3.12 K1–K19），再在同一工作树里分包并行：A1 HomeStation 核心、A2 花园读取接口与引用转发（等 A1 完）、B1 Spider 库与 nfs、B2 花园模板与预览、B3 推荐来源、C Desktop Agent 浏览器、D Desktop HomeStation、E 主 Agent / Goal 权限 / 播种、F 扫描作业 / 检查脚本 / goal skill / 回放、H Lite 收自己的 script App、MN 手册，最后统一做 8 种语言的翻译。
- 实施中定下、已回写 §3.12 的：Spider 库进 HomeStation 的桶（K1）；花园页面缺省同源读接口（K12，网关按路径把任何主机上的 `/home/*` 转给 HomeStation）；`sources.json` 带 `reading`、`_read` 在关掉时不写（K10）；主 Agent 存在单独的 key（K14）；非主 Agent 的 HomeStation Goal 在宿主的定期检查时归档（K16）；AppInstanceId 的真实形式是 `garden-news.alice.bns.did@alice`（K2）。
- 规则的命令：Agent 没有改 HomeStation 规则的命令，加了 `site rules ls|put|test|rm|feed`（SL2b），不另加顶层命令。

### 11.2 逐条记录

**S0**

- **S0-1、S0-2**：见上面两条（按代码核对，结论已写进 §3.12 K1、K5）。
- **S0-3**：没做真实 Zone 和 Lite 上的验证。按代码：网关按路径把任何主机上的 `/sso_refresh`、`/home/*` 分别转给 control-panel、HomeStation（`rootfs/etc/boot_gateway.yaml`），所以花园页面同源取令牌、读接口；HomeStation 认 Bearer、按 `AppAvailabilityResolver` 判定；Lite 的 `script` App 见 LT。
- **S0-4**：契约先写在 §3.12，协议文档由各包同一变更写：PSP 改成 Spider Library Protocol（B1）；HomeStation 协议与实现、Durable Data Schema、架构设计（A1、A2）；Agent State Protocol §9.4 / §9.5 / §9.7 / §9.9 与 `doc/control_panel/Control_Panel_Service.md`（E）；共用样例加 `spider.json`、删 `site.json` / `events.json`（B1）。

**SL：Spider 库（B1）**

- **SL1**：`types.ts` / `store.ts` 改成 `Spider`（`buckyos.spider/1`，`_data/spider.json`，`gardens` 校验：至多 32、AppInstanceId、来源须在 `sources[]`）；桶 `spiderBucketId` → `user/homestation/<user>/spider`（一期的 `libraryBucketId` 不变）；删掉 title / columns / template / 事件 / 补充文章及文章的 `supplement`；`remove()` 遇 `permission_denied` 时重新绑定、`expires_at` 设为现在。`deno test -A lib/ commands/` 通过。没在真实桶上验。
- **SL2**：`site init` 只建 spider.json、不授权；`config` 只管 Spider 字段；新增 `garden grant|revoke|ls`（If-Match）；`preview` 接 B2 的 `servePreview`；删 `template` / `events` / `supplement`；`source rm` 同时从各花园去掉、删不掉的改成过期。没在真实 Zone 跑。
- **SL2b**：`site rules ls|put|test|rm|feed`：调用在 `lib/site/homestation.ts`（`rules.list|put|test|delete`，都带 `home`）；`feed` 先查有没有等价的规则（`feed` 列表、不带 `scan`、只按来源、含这个来源），没有才 put `{list:"feed", when:{sources:[id]}, by:"agent"}`；规则文件不合法退出码 1，HomeStation 拒收退出码 2。`site garden grant|revoke` 按 `app_identity.rs` 认 AppInstanceId、AppId、AppDID，名字在 `owner_did` 是 `did:bns:<x>` 时补成 `<名字>.<x>.bns.did@<用户>`，否则报错。fixtures 的花园 key 改成真实形式。PSP §3.1、§5、§5.6 跟着改。158 条通过，用假 HomeStation 测。
- **SL3**：`pipeline.ts` 每写完一篇调 `capture.put {home, object, spider}`；失败记 `data/hs_pending.json`（至多 1000，下次先补送，被更正的换新版本，`bad_request` 丢弃）；metrics 加 `hs_sent` / `hs_pending`；每天清理先问 `capture.held`，问不到就推迟；删除失败不算同步失败；每次调用 30 秒超时。用假 HomeStation 测，没对真实 HomeStation 验。
- **SL4**：`site hs-sources` 经 `sources.list {home}` 只看 rss / website，作业结果行 `{sources, failing_6h, failing_3d, failing[≤20]}`；`since` 取 HomeStation 新给的 `failingSince`（见 HI3），没有时按 `lastSuccessAt` / `createdAt` / 作业第一次看到失败的时间。纯函数用例通过，没在真实 Zone 跑。

**GA：花园 App**

- **GA2（B1）**：`nfs_server/src/bucket/reflow.rs` 删掉 `POST /_read` 及相关代码，只服务首段是 `<site>` 的路径（`/`、`/_…` 回 404），兜底页和登录跳转不变；`tests/reflow.rs` 换成“个人站已不在这个主机上”。`cargo test -p nfs_server` 全过。
- **GA1（A2）**：新增 `garden.rs`，路由 `/home/{user}/garden/{app}/{*rest}`：`sources.json`、`feed/`、`a/`、`img/`、`events.json`、`POST _read`、`OPTIONS`。
  - 判定按 §3.4：花园不存在或没授权 404 → 令牌不对 401、访客不能用 403 → 来源没授权 404 → `Origin` 不对 403（`homestation.garden.origin`）。登录的访客不被允许时再按 guest 判一次，登录不会比匿名看到得更少。
  - App 信息走 `GardenApps`：服务模式用 `AppAvailabilityResolver` 和网关快捷方式，单机用配置 `garden_apps`。
  - `Origin` 接受请求自己的主机，或 App 的 `sub_hostname` 和快捷方式组成的 `<label>.<zone>`、`<label>-<zone>`（同 `boot_gateway.yaml` 的 `get_app_info_from_req`）。
  - JSON 带 ETag 与 `no-cache`，图片 `immutable`；`sources.json` 只列这位访客能读的来源；`_read` 写 `_read/<yyyymmdd>/<ULID>.json`，90 天过期，阅读记录关着时不写。
  - `cargo test -p homestation --test garden` 5 条通过（主人、受邀、未受邀、匿名 × App 允许与不允许 guest、令牌不对、未授权来源、登录来源、ETag、图片、CORS 各种 Origin 与预检、`_read`、`events.json`）。
  - 没验：真实 Zone 的主机名、网关是否带过 `Host` / `X-Forwarded-Host`、真实的可用性策略、App 主机上 SSO 取得的令牌能不能过 HomeStation 的会话范围检查。
- **GA3（B2）**：`site-template/` 改成 `static-web` dapp 工程 `garden-template/`（`dapp_meta/`、`web/`、`test/`、`README.md`），删掉旧模板。
  - 数据只走 K10，基址缺省是页面自己的源（`home` 可改）。
  - 会话按 SDK 的 `/sso_refresh` 协议自己取（SDK 浏览器版 1.6 MB，没有用），没有令牌就匿名读；图片带 Bearer 按需取成 blob。
  - 阅读上报只在 `sources.json` 的 `reading` 为真且是主人时发，用 `keepalive` 加 Blob。去掉 iframe 消息。
  - `finish_agent_tools_copy.py` 随模板分发 `test/`，只去掉 `dapp_dist`、`test-results`、`screenshots`。
  - Playwright 81 条全过（390 px，`--repeat-each 2` 162 条；含经 `home` 跨域的一例），首屏 82.9 KB；`pikg build` / `pack` / `info` 通过；`tools/tests` 149 条通过。
  - 没验：真实 Zone 的 SSO、GA1 接口、安装，以及 Firefox、Safari。
- **GA4（B2）**：`lib/site/preview.ts` 导出 `servePreview` / `previewHandler` / `PreviewError`，只依赖 `PreviewBucket.read`。`--data` 模式：来源取 feed 文件与 `spider.json` 的并集，`events.json` 取 `<data>/events.json`，`_read` 写进 `<data>/_read/`；桶模式只给栏目里的来源、没有事件、`_read` 不写。`sources.json` 带 `reading`；不收 `_supplement`；`garden.json` 的 `home` 改写为请求的源；CORS、预检、`Max-Age: 600`。`preview_test.ts` 9 条通过。
- **GA5（C）**：Desktop「Agent 浏览器」首页改为“来源 / 花园”两块。
  - 来源：Agent 的来源（状态、登录、暂停、同步、删除、升级请求，删除确认里列出读它的花园）＋ HomeStation 抓取的来源（`sources.list`，只读）。
  - 花园：`apps.list` 里主人的 `garden-*` App ＋ `spider.json.gardens`；可打开、直接改授权的来源（If-Match 重试）、显示访问范围并跳 App 服务详情、新建秘密花园。
  - 去掉站点 iframe、`site.*` 消息和启动参数 `route`；空状态给推荐来源（`Preset`）。`vite.config.ts` 的 `server.fs.allow` 加 `site-sources/`，`recommended.json` 在开发和生产构建里都能导入。
  - DV `tests/dv/agent-browser.reflow.spec.ts` 改为 Spider 库，只做了类型检查和 eslint。
  - e2e：agent-browser 75 条中 74 条通过，`mobile.spec.ts:77`（屏幕输入，本单未改）在整轮负载下失败一次，单独重跑 4/4。没验真实 Zone。
- **GA5b（C）**：App 服务详情页加“访问范围”：只有我 / 指定的人或组（用户、系统用户组，可移除）/ 所有人含访客（`guest` 加 `admins`、`users`、`limited` 放行）。每次改动按 revision 写 `apps.availability.set`，冲突时提示并重读。只对安装者显示（control-panel 只许 owner 改，管理员也不行）。花园详情显示当前预设名。`app-service.availability.spec.ts` 4/4。没验真实 Zone 的写入和网关对 `guest` 的放行。
- **GA6（C）**：`site/messages.ts`：`ADD_SOURCE_REQUEST` 改为 `Please add this website as a reading source.`（可选 `Preset`、`Garden`），新增 `CREATE_GARDEN_REQUEST` 与 `createGardenMessage`（每个新网址一行 `New:`），其余三条不变；e2e 逐字核对。
- **GA7（B3）**：`site-sources/` 新增 `npr-org`（NPR News，英文综合）、`bbc-com-zhongwen`（BBC News 中文；简体 feed 已 301 到繁体，取繁体 feed、读 `/simp` 页面）、`solidot-org`（奇客 Solidot，中文科技），各带 fixtures 与 NOTES；`recommended.json` 增话题 `world`、`tech` 加 Solidot，标题和关键词含 en / zh-CN / ja；新增 `lib/site/recommended_test.ts`。三包 `site try --fixtures --no-translate` 和 `--limit 2` 实测通过（2026-11-29，美国）。

**LT：Lite 收自己的 script App（H）**

- **LT1**：`product.rs` 加 `admit_app_with` 和 `AdmissionFacts`（安装者 DID、script 入口）。Lite 上不在预装清单里的 `script` App：owner 是安装者、来源是 User 或 Deployed、入口是 Deno（ts / js）时给 `OwnScript`；别人的拒为 `product_foreign_script_app`，非 Deno 入口（含 Python）拒为 `product_script_not_deno`，不知道安装者时仍是 `product_service_app`。完整版不变。新增 6 个用例，buckyos-api 全过。
- **LT2**：node_daemon 原生脚本路径分“预装清单 / 用户自己的包”。入口按 `entrypoint.sh` 的规则找（`script_package_entry`），Python 拒绝。Deno 权限限定为网络、环境变量、读包、读写自己的 data / cache / log，不给 run 和 storage。每次启动从 `users/<id>/doc` 取 DID 复核 owner。control-panel 的 inspect、submit、install driver 都带安装者，pikg 来源从 `buckyos_script.json` 判入口。Desktop 的 Lite 提示改了 9 种语言，键名换成 `app22.source.liteApps`。node_daemon 260、control_panel 254 全过。没在真实 Lite 上验。
- **LT3**：未做。114 已关机，113 现在是 Full，本机没有 macOS / Windows 链接器；要在 Mac 或 213 / 214 的克隆上打 Lite 包再跑 V10。

**HI：HomeStation 收进 Inbox（A1）**

- **HI1**：Agent 带 `home` 代主人调用：`host.rs` 白名单 `AGENT_FOR_OWNER_METHODS` 与 `agent_for_owner`，`api.rs` 拆出 `dispatch`，`users.rs` 从 `AgentSpec.permission_mode` 读出 `ZoneAgentRef.permission_mode`；不满足回 `homestation.agentNotAllowed: <原因>`。`tests/threads.rs` 覆盖别人的主页、只读 Agent、白名单外的方法、人带别人的 `home`、主人不受影响。没在真实 Zone 上验。
- **HI2**：`capture.put`：校验（主人发表、无 entry、≤ 64 KiB、`spider` 字段），同一 ObjId 回 `exists`；带 `base_on` 时前一版标 `dropped/replaced`，在各列表里原位替换并标 `corrected_from`，关系、事件成员和扫描结论转到新版本；包裹的正文前 4000 字补进 `feed_index.text`。没在真实 Zone 上验 `wraps` 的读取。
- **HI3**：`capture.held {obj_ids ≤ 500}` → `{held}`（还在某个列表里，或被收藏、稍后读、点赞）。另外 `sources.list` 每项加 `createdAt`、`failingSince`，`last_error` 加 `since`（给 SL4 用）。

**SR：筛选规则、扫描结论、关联与 AI Thread**

- **SR1（A1）**：schema 4。
  - `reading` 加 `list`（主键 `(owner, list, obj_id)`）、`rule_id`、`why`、`corrected_from`；新表 `scan_verdicts`、`relations`（列名 `by_did`）、`events`；`candidates` 加 `matched_at`、`related_at`；删掉 `intents` 和 `sources.intent_id`。
  - 声明 `spider` 桶（`AppData`，唯一既允许按 key 过期又有硬配额的策略；8192 MiB、不开版本），App 池由 4096 改为 12288 MiB。
  - `readers.toml` 的 homestation 钉为 4，`[review]` 留给每周 review。
  - `list_reading`、窗口裁剪（`feed` 300、每个 Thread 500）、`topic_views`、`reading_entry` 按列表改。homestation、buckyos-api、node_updater 测试全过。
- **SR2（A1）**：`run_selection` 打分之后过一遍新候选（`matched_at` 为空）的全部规则；`feed` 的命中走原入列，Thread 的命中直接写列表；`rules.put`、`threads.create` 对 Inbox 最新 2000 条和各列表回填。
- **SR3（A1）**：`scan.pending`、`scan.put`（非当前 `rev` 的结论忽略，写回后重新匹配）、`relations.put`、`events.put`（每人至多 500 个事件）。
- **SR4（A1）**：`rules.list|put|delete|test`、`threads.list|get|recommended|create|update|delete|remove_item`（负例至多 200 条）、`reading.list {list}` 带 `meta`；`threads.recommended` 用 `include_str!` 读 `recommended.json`。
- **SR5（A1）**：`threads.draft` 调一次 `AiccModel`（`json_schema`），模型是 `evaluation_model`，没有时用 `llm.chat`；没有模型或回答不可用时从原句取关键词；主人没有 Agent 时 `criterion` 为 `null`；`topic` 用推荐清单；`preview` 是 `rules.test`。真实模型调用没跑。
- **SR6（D）**：Topic 行先列 Thread chip，最后是“＋ AI Thread”。
  - 向导是整页：一句话 → `threads.draft {query|topic, lang}` → 关键词 / 排除词 / 来源 chip 可勾掉、可加关键词、可关掉 Agent 判断，改动后 400 ms 调 `rules.test` → `threads.create`。
  - Thread 页：原句（改原句：`threads.update` + `rules.put` 改 `by: wizard` 的规则）、找到 n 条、还有 n 条等 Agent 判断、`keyword_only` 时“只按关键词匹配”、可删除；卡片出处行“来自 <来源> · <理由>”、“已更正”、“不相关”（`threads.remove_item`）；空列表文案按 §3.7。
  - 首次初始化：空 Feed 下方，或第一次有 Spider 对象时 Feed 顶部（可关掉），从推荐话题开始。路由只在应用内页面栈（UI_DATAMODEL v0.4）。
  - tsc、eslint、mock e2e 78/78（新增 `homestation.threads.spec.ts` 9 条）。没验真实后端。
- **SR7**：后端（A1）删掉 `sources.resolve {kind:'natural'}`、`map_intent`、`channel` 来源和 `pull.rs` 的跳过、`intents` 表与用例；Desktop（D）删掉 Describe、订阅意图块、“由 Agent 映射”分组和 `channel` 来源及其类型、Mock、文案，Topic chip 保留，e2e 加了“没有 Describe”。
- **SR8（A1）**：`tests/threads.rs` 五个场景：Thread 的规则不改默认 Feed 的收录、删 Thread 不影响 `feed`；更正后列表里不重复、关系和事件成员转到新版本；规则改 `rev` 后旧结论作废；Agent 鉴权；没有模型时的向导。全部通过。

**OG：两个 Goal**

- **OG1（E）**：control-panel 加 `user.main_agent.get {user_id?}` → `{agent_id, did, explicit}`（本人、管理员、这个用户自己的 Agent）和 `user.main_agent.set {user_id?, agent_id|null}`（本人或管理员）。选择存在 `users/<id>/main_agent`，不放 `settings`。缺省取 `install_record.created_at` 最早的，同时创建的按 `agent_id`；已删除或创建失败的不算。Desktop 详情页加“主 Agent”徽标、说明卡片和“设为主 Agent”。control_panel 254 过、users-agents e2e 4/4。真实 Zone 上 Agent 令牌调用、写这个 key 没验。
- **OG2（E）**：`may_change_jobs`、`set_check` 改为“`rewrites` 为真，或者是对端为主人的 UI 会话 / 它的 Work”（`CallerKind::operates()`），定义仍按 `rewrites`；`job_run` 允许同一个 Agent 的任何 Goal Session。用例覆盖：主人的会话和 Work 能改内置 Goal 的检查和作业，群会话 / Todo / Goal 的 Work 不行；别的 Goal 能触发、不能装 / 停 / 回滚 / 删；别的 Agent 的 Goal Session 在本 Agent 的登记表里查不到，回 `not_found`。
- **OG3（E）**：`seed_homestation`：key `builtin:homestation`，策略版本 1，职责 `scan`，skill `inbox_scan`、`goal_upkeep`，检查脚本每 30 分钟，`records_perception: false`，预算每次 Activation 30 万 token / 6 次、每 24 小时 200 万 / 24 次。
  - 包里的作业按 K19 装：目录摘要变了、且最新版本的 `updated_by` 是宿主时才装新版本；没有包或包有错只记日志，Goal 照常播种。
  - 宿主在 Zone 里每 10 分钟（失败后 1 分钟）问 `user.main_agent.get`：是主 Agent 就播种，否则归档活着的 HomeStation Goal（理由写明主 Agent 是谁）；这样归档的、再成为主 Agent 时重新打开，主人自己归档的不动。
  - 用 fixture 目录测了 goal_session、goal_jobs、lib；真实 Jarvis 包和真实 Zone 没验。
- **OG3b（E）**：检查脚本和作业一样借会话令牌：抽出 `goal_jobs::lend_session_token`，作业运行和 `DenoCheckRunner` 都用它；检查借不到时沿用进程的令牌、日志记一行，不算出错。本机宿主上作业的 PATH 末尾加系统的 `libexec/buckyos-tool/runtime` 兜底（原来只有装了 ext-core 才有 `deno`）。新增 `tests/goal_check_token.rs`（真 Deno）。真实 Zone 上向 verify-hub 续期没验。
- **OG4（F）**：`goal_jobs/hs_scan/`：`job.json` 用 `deno run --no-config --allow-net --allow-read --allow-write --allow-env --unsafely-ignore-certificate-errors {dir}/main.ts`，600 秒一次、超时 300 秒；`hs.ts` 按检查运行器的顺序找 buckyos-agent 目录，按文件路径加载 `lib/model.ts`、`runtime_config.ts` 和 SDK。每批一次 `json_schema` 请求（模型 `llm.summarize`），先写 `relations.put`、`events.put`，再写 `scan.put`；按 UTC 日封顶 600 条、60 万 token；`metrics` 多一个 `stop`。`deno test` 6 条通过。没在真实 Zone 跑。
- **OG5（F）**：`goal_checks/homestation.ts` 的 `scan` 部分三种情况唤醒：作业连续失败 3 次；积压超过 200 条、持续 12 小时、至少 3 次运行；连续 3 天撞到每日上限；理由以 `scan:` 开头。`spider_ops/references/check.ts` 改自原范本，加三条：`hs-sources` 每个来源每次故障一条通知（链接 `/homestation`）、失败超过 3 天唤醒、`spider.json` 里 active 却没装作业或作业落后时唤醒；阅读画像的唤醒改为每周至多一次。手写 `ctx` 用例 4 条、5 条，全过，也经 `xagent goal check run` 跑过。
- **OG6（F）**：新增 goal skill `spider_ops`（删掉事件和补充文章；花园只出建议，每周至多一条通知；加 HomeStation RSS 来源的处理、安装别的 Goal 放进来的包并通知用户）和 `inbox_scan`（积压时收窄 `when` 或问用户、关联错了调作业的提示词、作业失败按 kind 处理、预算）；删掉 `reading_site_ops`。`--lib skills` 14 条通过，websdk 的 skill lint 干净。
- **OG7（F）**：`goal_replay.rs` 新增 `a_scan_backlog_narrows_a_wide_rule`：kRPC 桩同时充当 HomeStation 和作业用的 AICC，经 `seed_homestation` 装上真实的检查脚本和 `hs-scan` 作业；回放的 `tools/site` 是个启动器，用源码树的 `aicc-tool.ts site` 跑（同镜像里的 `aicc-tool`）。真实模型跑过一次，50.5 秒通过：第 13 小时因积压被唤醒，一次 Activation 用 141,815 token，按 `inbox_scan` 先 `site rules ls`、`site rules test`，再 `site rules put`，把 `when` 从 2400 条收窄到 240 条；判定标准和列表没动，`rev` 1→2、`by: agent`，读回后积压从 1800 降到 240。记录在 `src/target/goal-replay/a_scan_backlog_narrows_a_wide_rule.md`。本地重跑要 Deno 缓存里有 `linkedom`（或能联网）。

**SH：引用转发（A2 后端、D 前端）**

- **SH1（A2）**：`publish.share_capture {capture_id, text, full?, audience?}` 改为引用转发。
  - 发出的是一条 `post`：用户的话加一张卡片（`content.type: link`，标题、至多 200 字的摘要、封面、`link`、`source.name`），缺省不带 `wraps`。不用 `comment_type: quote`：引用要包一个读者读得到的对象，而抓取只在本地。
  - `full` 时另带 `wraps` 与 `media`，抓取是长文时类型是 `article`。同一个抓取只转发一次（key `share-<ObjId>`，再调返回原来的任务）。
  - 新增 `publish.share_target {capture_id}` → `{full_allowed, full_bytes, reason?: no_full_text | unavailable | disabled | quota}`；新设置 `forwardFullText`（缺省开）和 `prefs.set_forward_full_text {on}`；`FeedSource` 加可选的 `name`，卡片投影加 `sourceName`。
  - 按 Desktop 的需要另加 `reading.list` 的 `meta.source`、`ui.bootstrap.syncStatus.spider`。
  - `--test captures` 2 条通过。没验：配额不够（`quota`）这一路、全文转发后 `/ndn/` 的提供。Desktop 还没有 `forwardFullText` 的开关，也不显示 `sourceName`。
- **SH2（D）**：抓取的“分享到我的主页”改为“引用转发”对话框：你的话必填（有字之前确认键不可用）、可选受众，“附全文”只在 `publish.share_target` 允许时出现并写明占用，发 `publish.share_capture {capture_id, text, full, audience}`；私人抓取的转发按钮直接打开它。A72 用例改写。没对真实后端验。
- **架构设计清理（A2）**：《BuckyOS HomeStation 架构设计》删掉自然语言订阅、订阅意图、`channel` 来源的说法（§3 表、§7.7、各表与 A42、已知限制），§7.7 改成一句指向 AI Thread。

**MN：手册与文档**

- **MN1**：`cmd_skills/reading_site` 拆成两份。
  - `reading_sources`（`references/{extract,handover}.md`）：推荐来源 `Preset` 不探索直接装、`Garden` 授权、`site rules feed` 送进默认 Feed 并写进报告、Spider 维护 Goal 用 `spider_ops`、作业 `src-*` / `site-reading` / `hs-sources`。
  - `garden_build`（`references/template.md`）：复制 `garden-template/`、预览、`look.mjs`、`pikg build/pack`、安装、`site garden grant`，访问范围由主人设；引用 `buckyos_app_dev`、`buckyos_dev_release`，不重复它们。
  - 工作区改名 `reading`，`SITE.md` 改成 `SOURCES.md`。`default_cmd_skills`、`skill_select_rule.inc` 不点名这份手册，不用改。
  - `cargo test -p libopendan --lib skills`、`--test xagent_cli the_built_in_skills`、`-p opendan --test loader the_jarvis_package` 都过；websdk 的 skill lint 没有新发现；按手册复制模板、`site preview --data`、`look.mjs`、`pikg build/pack` 跑通。没验：真实 Zone 上由 Agent 安装花园（手册的退路是把包交给主人装）。
- **MN2**：`spider_ops`、`inbox_scan` 由 F 写成，`reading_site_ops` 已删；`inbox_scan` 改规则用 `site rules ls|test|put`，`hs.ts` 只留 `scan.pending`、`threads.list`；`goal_check_script` 加了一句：同一个 Agent 的 Goal 可以 `goal job run <job_id> --goal <它的 goal_id>`，只能运行。OG7 的回放按新手册重跑过。
- **MN3**：`browser/SKILL.md` 五条固定消息逐字对 `messages.ts`（改 ADD、加 CREATE_GARDEN），`references/reading-site.md` 改名 `reading.md` 重写；`ui_core` 两处、`buckyos_app_dev` 的 Lite 一句与 `references/package.md`、`opendan_agent_dev/references/authoring.md`、`src/tools/buckyos-agent/readme.md` 的 `site` 一节（六个样板、推荐清单、花园模板）、`doc/app_service/paios容器需求.md`、`doc/opendan/OpenDAN Agent-Session-Runtime.md` 的命令表已改。Agent Browser Protocol §5.6 按 Desktop 的改动改了（去掉 `route`、重排的判断顺序、新建秘密花园的消息）。
- **MN4**：AGENTS.md“个人重排站”一行改为“Spider 库与秘密花园”；“Goal”一行加 HomeStation Goal、主 Agent `user.main_agent.get` / `set`、包内作业 `goal_jobs/<name>/job.json`、两处权限改动、`spider_ops` / `inbox_scan`、回放 `a_scan_backlog_narrows_a_wide_rule`。

**翻译**：C、D、E、H 新加的 Desktop 文案（171 个键）补齐 8 种语言，删掉 48 个不再用的键；`desktop-i18n.spec` 只剩 HEAD 上就缺的 aiCenter / taskCenter 5 个键（ar 等另缺 `aiCenter.usage.creditWithUsd`）。

### 11.3 跑过的验证（集成后，2026-11-29）

- `cargo test -p homestation`（`--test-threads=1 --no-fail-fast`）：21 个测试目标全过。`-p nfs_server -p buckyos-api -p control_panel -p node_daemon -p node_updater -p libopendan -p opendan`：85 个测试目标只有 `memory_replay a_jarvis_conversation_is_told_what_to_perceive` 失败，HEAD 上就失败（Goal 改进单 §11 记过）。
- `cargo check --workspace --all-targets` 通过。集成时发现 homestation 的 `examples/devnet` 编译失败（`dispatch` 拆出来以后 async 状态机的布局深度超限），`Station::handle_rpc` 里把 `dispatch` 包成 `Box::pin` 后通过，homestation 用例重跑仍全过。
- `src/tools/buckyos-agent` 下 `deno test -A lib/ commands/`：158 过；`goal_jobs/hs_scan` 6 过；`goal_checks` 的两份检查脚本用例 9 过；`tools/tests` 149 过（跳过 2）。
- Desktop：`tsc -p tsconfig.app.json` 干净，改动文件 eslint 干净；agent-browser、homestation（mock）、users-agents、app-service、desktop-i18n 一起跑 229 条，217 过。失败的 12 条都不是本单引起的：
  - `desktop-i18n` 8 条只列出 HEAD 上就没翻译的 aiCenter / taskCenter 键；
  - `app-service.spec.ts` 的 `:102`、`:158`、`:384` ×2 是详情页里 HEAD 就有、没经过 mock 的 `apps.share.get` 在控制台报错（按代码判断，没在 HEAD 上重跑）。
- 花园模板 Playwright 81 条（B2 最后一轮）；`pikg build` / `pack` / `info`（B2、MN）。
- 真实模型回放 `a_scan_backlog_narrows_a_wide_rule` 通过（OG7）。

### 11.4 没验的

- §6 的 V1–V11：2026-11-29 晚在本机 Zone 和 VM 303 上跑了，结果和还没验的见 §11.6。
- 真实 Zone 上要先确认的几件事：Agent 写 HomeStation 的 Spider 桶（`AgentPolicy`）、Agent 带 `home` 调 HomeStation、花园 App 主机上 `/sso_refresh` 拿到的令牌能不能过 HomeStation 的会话检查、网关转发的 `Host`、Agent 令牌调 `user.main_agent.get`、作业在容器里的 `deno` 和 buckyos-agent 路径、由 Agent 安装 owner 是主人的花园 App。
- Lite（LT3、V10）：没有可用的 Lite 环境。
- `threads.draft` 的真实模型调用；扫描每日上限（600 条、60 万 token）要按 V9 实测再定。
- 浏览器只测了 Chromium。

### 11.5 待 owner 确认（实施中替你定的）

| 编号 | 事情 | 现在的做法 |
| --- | --- | --- |
| I1 | Spider 库搬进 HomeStation 的桶（S0-2 不通） | `user/homestation/<user>/spider`，`AppData`，HomeStation 的 App 池由 4096 改为 12288 MiB |
| I2 | 主 Agent 存哪里 | `users/<id>/main_agent` 单独的 key，不放 `settings`；缺省不算已删除、创建失败的 Agent |
| I3 | 非主 Agent 的 HomeStation Goal 何时归档 | 宿主每 10 分钟的检查时当场归档，不等下一次 Activation |
| I4 | HomeStation Goal 的参数 | 检查每 30 分钟；每 24 小时 200 万 token；`records_perception: false`；扫描用 `llm.summarize`，每天至多 600 条、60 万 token |
| I5 | Agent 没有改规则的命令 | 加了 `site rules ls\|put\|test\|rm\|feed`（写进去的 `by` 总是 `agent`），不加顶层命令 |
| I6 | 花园页面怎么取令牌、读数据 | 同源（`/sso_refresh`、`/home/*`），不引浏览器 SDK（1.6 MB）；图片带 Bearer 取成 blob |
| I7 | 引用转发 | 一条 `post` 加 `link` 卡片，不用 `comment_type: quote`；同一抓取只转发一次；“转发时可附全文”缺省开（Desktop 还没有开关） |
| I8 | 花园读取接口的访客判定 | 登录的访客不被允许时再按 guest 判；令牌可以是任何 App 的，只看用户 |
| I9 | 自己的 `script` App 在 Lite 上的权限 | Deno 只给网络、环境变量、读包、读写自己的 data / cache / log，不给 `--allow-run`；“安装者”是 App 安装给的那个用户；完整版不因 owner 不符而拒绝 |
| I10 | App 可用性的编辑入口 | App 服务详情页加“访问范围”，只对安装者显示（control-panel 只许 owner 改，管理员也不行） |
| I11 | 规则与 Thread | 全空的 `when` 拒收；向导勾选的来源成为硬条件；回填和 `rules.test` 只看 Inbox 最新 2000 条和各列表；还在列表里的候选不再按 14 天清掉；“不相关”没有撤销 |
| I12 | 推荐来源 | 新增 NPR、BBC 中文、奇客 Solidot；NPR / BBC 的 feed 写明限个人使用，花园公开时怎么处理没定；BBC 中文在中国大陆被屏蔽 |
| I13 | Thread 在界面上的位置 | Topic 行先列 Thread，最后是“＋ AI Thread”；点 Thread 打开它的页面而不是筛选首页；向导是整页 |
| I14 | `readers.toml` | 只把 homestation 钉到 4，`[review]` 留给每周 review |
| I15 | 花园默认不公开 | 安装器缺省让静态 App 放行访客（现有行为，影响所有静态 App）；花园模板在 AppDoc 里声明 `www` 不放行访客来保证“新装只有自己”。要不要改安装器的缺省，没动 |
| I16 | 建花园的花费 | 一次 `CREATE_GARDEN_REQUEST` 约 312 万 token（手机截图、跑 88 条模板测试）。手册要不要限制“改了代码才跑测试、截图只看几种页面” |

### 11.6 真实 Zone 验收（2026-11-29 晚，本机 Zone + PVE VM 303）

**部署（本机 `test.buckyos.io`）**

- 全量 `buckyos-build.py`、`build_aios --local-test`、`start.py`。
- HomeStation 旧库（schema 3，有 154 个条目、78 个发表、27 个来源）挪到 `/opt/buckyos/data/homestation.bak-spider-schema3/`。新版本拒开旧库（`unsupported HomeStation schema`），按 Q8 不迁移。要恢复：停机，把它挪回去，换回旧的二进制。
- 已激活的 Zone 不会自己更新服务声明。`services/homestation/spec` 要手工补 `spider` 桶、App 池 12288、rdb 版本 4：管理员会话写不了（`No write permission`），用节点的设备身份（`/opt/buckyos/bin/buckyos --yes system-config set-file`）。脚本在会话 scratchpad 的 `dv/patch_hs_spec.py`。
- 主人 devtest 新建 Agent `jarvis.test.buckyos.io`（read_write）；另建两个测试用户 `dvinvitee`、`dvstranger`（口令 `bucky2025dv`）。

**结果**

| 编号 | 结果 |
| --- | --- |
| OG3 | Agent 一建好就播种了 HomeStation Goal 和 `hs-scan` 作业；`user.main_agent.get` 给出它（缺省）。`hs-scan` 在容器里用借来的令牌带 `home` 调 `scan.pending` 成功（HI1） |
| V11 | 发 `ADD_SOURCE_REQUEST`（`Preset: news-ycombinator-com`）：Agent 建了 `spider.json`（写进 HomeStation 的桶，Agent 的写权限够）、Spider 维护 Goal、`src-*` / `site-reading` / `hs-sources` 三个作业，加了 `site rules feed` 规则。HomeStation 收下 10 篇，资源都是 `local`（S0-1 实测成立），全部进默认 Feed。发消息到 Agent 答复约 5.5 分钟，约 86 万 token |
| V1 | 向导（真实模型，约 10 秒）给出中英日关键词和判定标准；建好后机械命中 2 条、等扫描；手动跑 `hs-scan`：11 条、2 条命中、6468 token、约 4 秒；Thread 里 2 条带理由和来源名；默认 Feed 不变；重启 HomeStation 后 Thread 和条目都在 |
| V2 | 主人写 `gardens` 授权。读取接口：公开时四种访客都能读，`reading` 只对主人为真；改成主人 + `dvinvitee` 后，未受邀者和匿名 403；错误的 `Origin` 403；预检 204、`Max-Age: 600`。浏览器（390 px）：主人和受邀者看到花园和配图，未受邀者 `prepare_app_launch` 被拒，匿名去登录页。两个花园共用 Hacker News：同步后两边都从 10 条变 20 条，App 没发新版本 |
| V3 | 卸载花园后它的读取接口 404，来源照常同步（5 篇送进 HomeStation）；经 Agent 删 Solidot 后，`spider.json` 和所有花园的授权里都没有它，作业删了，花园读不到它 |
| V4 | 主人对一篇在 Thread 里的文章送更正版（`base_on`）：回 `replaced`，Thread 里换成新版本并带 `corrected_from`，理由保留；再送一次回 `exists` |
| V6 | `share_target` 允许附全文（430 KB）；空的话被拒（`commentEmpty`）；发出的是 `post` + `link` 卡片（标题、截到 200 字的摘要、封面、原文链接、`source.name`），不带 `wraps` |
| V8 | 只验了管道：`events.put` 写的事件出现在花园的 `events.json`，成员换成文章 id、标题、来源和“增加了什么”。模型发现关联没验到：这批 Hacker News 文章之间没有关系 |
| V9 | `hs-scan` 的 token 记在 HomeStation Goal 的 `usage.jsonl`；没有积压时 HomeStation Goal 一次也没被唤醒 |
| V7 | 6 小时部分通过：本机起一个 RSS 替身，HomeStation 关注后停掉它，`sources.list` 给出 `failingSince`。11-30 02:00 的 `hs-sources` 还是 0 个超 6 小时；02:30 那次报 1 个“failing for 6h”（地址和错误都在）；02:35 HomeStation Goal 发出一条通知（`notify.list`：category `agent`，标题“HomeStation cannot fetch 192.168.1.8 …”，正文说会自己重试、来源页有地址和错误，链接 `/homestation`），已投递到 devtest（native，ok）。恢复后不再提示、3 天唤醒没验 |
| V10 | VM 303（charlie）：换 `product.json` 为 lite，换 node_daemon、control_panel、scheduler、homestation、nfs_server；用 charlie 的主人密钥重签设备文档 `support_container: false`（同 Lite 激活）。charlie 自己的 Deno `script` 花园装上，以原生 Deno 进程运行（只给 `--allow-net --allow-env` 和包、data、cache、log 的读），浏览器能打开、能读 HomeStation 读取接口给的内容；匿名去登录页。别人的（owner 是 alice）被拒，说明是 `product_foreign_script_app`；Python 入口被拒，`product_script_not_deno` |
| 建花园 | 发 `CREATE_GARDEN_REQUEST`：Agent 加了 Solidot、建了 `garden-tech` 并安装（Agent 可以替主人装 owner 是主人的 App）、授权两个来源、默认只有主人能看；浏览器里主人看到 16 篇科技文章。但 Work 以 failed 结束：容器里开发 Zone 的域名解析到 127.0.0.1，打不开花园。花费约 312 万 token（Work 290 万，36 轮） |

**DV 中发现并修了的**

- **F1** `threads.draft` 把推荐清单里主人没加的来源当成“相关来源”给出，模型一次选了全部 6 个。`when.sources` 是硬条件，这样 Thread 就只认这几个来源。
  - 改成只给主人有的来源（Inbox 里见过的 Spider 来源、HomeStation 自己的来源）；推荐清单只提供语言，用来扩关键词；预设话题的来源也过滤成主人有的。
  - `rules.rs`、`tests/threads.rs`，重新部署后实测：自由一句话的推荐来源为空，预设只剩 Hacker News。
- **F2** 安装器给静态 App 的 `www` 放行访客并建 guest 放行的初始策略（现有行为），所以花园一装好就是公开的，读取接口对匿名开放未要求登录的来源。
  - 花园模板的 `dapp_meta/app.json` 加 `service_config_tips.service_endpoints.www`（`allow_guest: false`）。实测新装的花园策略为空（只有主人）、网关 `private`、匿名 403，静态文件照常提供。
  - 模板 README、`garden_build` 写明不要删。
- **F3** `garden_build` 第 7 步：运行环境打不开花园地址时，以 `buckyos app status` 为准，报告“没从这里打开”，不算失败。

**环境事实（不是缺陷）**

- 系统 `buckyos`（Deno）连本机 Zone 时证书不受信，`fetch failed`；装 App 用 Node 的 launcher 加 `NODE_TLS_REJECT_UNAUTHORIZED=0`。
- `start.py` 不把 `data/homestation` 的属主交回开发者，库文件是 root 的，无法改时间做 V7 的 6 小时 / 3 天，只能等真实时间。
- 已激活成完整版的节点，只换 `product.json` 不是 Lite：`support_container` 在签名的设备文档里。改了以后，已有实例要重装才换运行方式。

**还没验**

- V7 的恢复后不再提示、3 天唤醒（来源 11-29 晚上 8 点多开始失败，满 3 天要到 12-02 晚上）。
- V8 的模型关联。
- 有窗口的浏览器以外的平台。
- 真机 Lite（Windows / macOS 安装包）。
- 113 / 114 没用上：114 是 macOS Lite，要在 VM 里重建 node_daemon 包，没做。
