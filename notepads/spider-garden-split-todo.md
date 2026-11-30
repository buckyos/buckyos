# 原站 Spider 与秘密花园分离，Spider 对象进入 AI Thread：实施 TODO

2026-11-29 立项 · 代码基线 `d3d09d3df`（个人重排站在 `e2a1ba2fa` 提交，Goal 作业在 `5b197b11e`）· 状态：**未实施。owner 已于 2026-11-29 分两轮答复 Q1–Q13，正文已按答复改写。§10.3 有三条我从答复推出来的做法，请确认**

需求来源：[BuckyOS Spider 开发纪要](<../product/agent_browser/BuckyOS_Spider_CodeAgent_开发纪要.md>)（下称“纪要”）、[Personal Agent 如何帮用户更好地读互联网](<../product/agent_browser/buckyos的personal agent如何帮用户更好的读互联网.md>)（下称“方向”）、[Agent 浏览器二期 TODO](agent-browser-phase2-todo.md)（下称“二期单”）、[Personal Site Protocol](<../doc/opendan/protocol/Personal Site Protocol.md>)（下称 PSP）。

姊妹单是 [AI Topic Goal Session 与画报](ai-topic-goal-pictorial-todo.md)（下称“画报单”），它依赖本单的 HI、SR、OG 三组。

## 0. 怎么用这份文档

**给 owner。**

- §1.2 是按你的答复改写后的理解。§10.1、§10.2 是你的原话和我怎么落实的，请看落实有没有偏。
- §10.3 是三条我从答复推出来、你没有直接说过的做法：HomeStation 内置 Goal 兼管来源维护、内置 Goal 的作业放开给主人的 Work、事件改成 HomeStation 里的关联。
- 纪要说“Home Station 已经有添加 AI Thread 的入口”，代码里其实没有（§2.2），本单从头做。

**给 CodeAgent。**

- §2 是按基线核对过的事实，行号以基线为准，动手前再核对。标“没验证”的先在 S0 验证。
- §3 是设计。名字和字段可以调整，调整后回写本文和协议文档。**跨包契约先写协议文档再写代码**（S0-4）。
- §10.1、§10.2 已定案。§10.3 没有回复之前按其中的做法实施。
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

1. **原站 Spider 是独立的来源维护。**
   - 一个来源是一个来源包加一个 Goal 作业，产出的文章和 FeedObject 进 Spider 库。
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
6. **从 Inbox 到待读的模型扫描，是 HomeStation 的内置 Goal Session**（Q13）。它同时在对象之间建立关联：同一件事、后续报道……事件页就由这些关联得来。
7. **AI Thread 是一个有自己待读列表的话题。** 用一句话建立，经推荐向导拟出第一条规则（Q12），以后新到的对象照样过规则。Thread 的规则只往 Thread 的列表里放，不影响默认 Feed。持续找新、出画报是画报单的事。
8. **抓取来的对象分享到主页，是带自己话的引用转发（Q7）。**

### 1.3 名称对照

纪要要求先写清产品名和代码的映射：

| 产品名 | 代码里 |
| --- | --- |
| 原站 / 来源 | Agent 的来源：来源包（`source.json`、`extract.ts`）＋ Goal 作业 `src-<source>`（PSP §4、§5）。HomeStation 的来源：`sources` 表里的 rss / website（`spider.rs`） |
| Spider 库 | 用户 reflow 桶里的 `_data/`、`_src/`。本单起不再有“站”的部分 |
| 秘密花园 | 一个 `static-web` 或 `script` App，一个花园一个。默认模板由现在的 `site-template/` 改成 dapp 工程 |
| 统一内容读取接口 | 本单新增：HomeStation 的 `/home/<user>/garden/<AppInstanceId>/…`（§3.4） |
| Inbox | HomeStation 的 `candidates` 表。签名 inbox（`PUT /home/{user}/inbox`）收到的对象也落在这里 |
| 待读列表 | HomeStation 的 `reading` 表，本单起分列表：`feed`（默认 Feed）和每个 Thread 一个 `th-<id>` |
| 筛选规则 | 本单新增：机械条件，加可选的扫描标签 `scan:<rule id>`。默认 Feed 原有的打分是内置的那一条 |
| 关联、事件 | 本单新增：扫描在对象之间建立的关系（同一件事、后续……），事件是“同一件事”的一组（§3.8） |
| HomeStation Goal | 本单新增的内置 Goal，在主人指定的 HomeStation Agent 里。职责：`sources`（原站 Spider 维护）、`scan`（Inbox 扫描与关联）；画报单再加 `topics` |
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
  - `validate_feed_object`（`protocol.rs:624`）收 PSP 的外壳，共用向量在 `doc/opendan/protocol/fixtures/site/feed_object_vectors.json`。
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
来源包（HomeStation Goal 的工作区）─install─► 作业 src-<source>（site sync，不推理）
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
HomeStation Goal（内置）：作业 hs-scan（按批调模型）── scan.put / relations.put ──┘
                          作业 src-*、hs-sources（来源状态）、检查脚本 ── 抓不到时提示用户
```

分工：

- **HomeStation Goal**（内置）管来源维护和 Inbox 扫描。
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

**HomeStation 读这个桶。** `site init` 用主人的会话给 App `homestation` 授权：前缀 `_data/` 的 `read`、`list`，前缀 `_read/` 的 `create`（`bucket.grant`）。HomeStation 以“主人 + homestation”的身份读，S0-2 验证这条路。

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
  - 本单：`capture.put`、`rules.*`、`threads.list|get`、`reading.list`、`sources.list`、`scan.pending`、`scan.put`、`relations.put`、`events.put`、`settings.agent`；
  - 画报单再加 `threads.create`、`threads.set_follow`、`inbox.search`。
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
- **没有 HomeStation Agent 的用户。** 没有扫描，带 `scan` 的规则不会命中。向导在这种情况下不加 `scan`，Thread 页注明“只按关键词匹配”。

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

### 3.9 HomeStation Goal（内置）

- **一个用户一个**，放在 HomeStation 设置里指定的 Agent（新字段 `settings.agent`，缺省是主人的第一个 Agent，在 HomeStation 设置里可以换）。
  - OpenDAN 宿主播种它，做法同 `seed_self_improve`：key `homestation`，有策略版本；只有这个 Agent 是主人的 HomeStation Agent 时才播种（问 HomeStation 的 `settings.agent`）。
  - 换了 Agent 以后，旧的那个在下次 Activation 归档自己（理由写明）。
- **职责**（同 `self_improve` 的写法：每项一份 goal skill，检查脚本按职责分函数，Activation 的理由写明是哪项）：
  - `sources`：原站 Spider 维护。skill 由 `reading_site_ops` 改名为 `spider_ops`，只管来源，加上 HomeStation RSS 来源的检查（§3.10）；阅读只出建议（§3.3）。
  - `scan`：§3.8，skill `inbox_scan`。
  - 画报单再加 `topics`。
- **检查脚本**放在 Jarvis 包的 `goal_checks/homestation.ts`，Agent 可以改（内置 Goal 的包内配置只是初始状态）。
- **作业**：`hs-scan` 和 `hs-sources` 由播种装上；`src-<source>` 由加来源的 Work 装（下一条）。
- **权限放开一小步**（§10.3 R2）：主人的 UI 会话和它发起的 Work，可以改内置 Goal 的作业和检查脚本，定义仍然不能改。`may_change_jobs`、`set_check` 的判定里，把“`rewrites` 为真”换成“`rewrites` 为真，或者是主人的 UI 会话 / 它的 Work”。这样加来源的 Work 能把作业装进这个 Goal。

### 3.10 HomeStation 的 RSS 来源进维护列表（Q9）

- `spider.rs` 照旧直接构造 FeedObject。
- **作业 `hs-sources`**（每 30 分钟，`site hs-sources`，不推理）经 `sources.list` 读主人 HomeStation 的来源，把连续失败超过 6 小时的写进 `metrics`。
- **检查脚本**据此给用户发通知，每个来源每次故障至多一条：“HomeStation 抓不到 <来源> 了：<原因>”，链接到 HomeStation 的来源页。这一步不唤醒 Goal。
- 失败超过 3 天时唤醒 Goal。Goal 看原因，可以由 Agent 接成 Spider 来源的（要渲染、要登录、改了地址），按升级请求的做法问用户一次。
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
  - 来源包、`site source put` 都照旧，只是写进 `spider.json`；作业装进 HomeStation Goal（`agent-session goal job put src-<source> --goal <HomeStation Goal>`）。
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

## 4. 任务

### 4.0 S0：核对与契约（先做）

- [ ] S0-1 **资源可达性。** 用一篇真实 `site sync` 产出的外壳，在本机 Zone 上手动走一遍 HomeStation 的资源准备（`prepare_resources`，`resources.rs:339`），确认 `wraps`、`cover`、`media` 能取到，再确认 Spider 清理掉文件后会怎样。结论决定 §3.6“资源”一条用哪种做法。
- [ ] S0-2 **HomeStation 读 reflow 桶**：`bucket.grant` 给 App `homestation` 以后，HomeStation 服务能以主人的名义读 `_data/`、写 `_read/`。做不到时改成 HomeStation 自己声明一个桶存 Spider 库，回写 §3.2。
- [ ] S0-3 **花园 App 的可行性**，在本机 Zone 和 Lite 各做一次：
  - 一个最小的 `static-web` App 页面经 SSO 取会话令牌，跨域调 HomeStation 的一个测试路由；
  - HomeStation 能从令牌里认出用户和 App，能按 `apps.availability.check` 的规则判定；
  - App 允许 `guest` 时匿名也走得通；
  - 在 Lite 上手工装一个 owner 是自己的 Deno `script` App（临时放开准入），确认 node_daemon 能起它。
- [ ] S0-4 **先写契约**：
  - PSP 改成 Spider 库：§2 的 key、`spider.json` 与 `gardens`、§5 的子命令；原 §6 的页面部分改成“花园模板的约定”，原 §3.5 事件改成指向 HomeStation。
  - `doc/homestation/HomeStation 协议与实现.md`：`capture.put`、`rules.*`、`threads.*`、`reading.list {list}`、`scan.*`、`relations.put`、`events.put`、花园读取接口、引用转发、Agent 调用的鉴权。
  - `HomeStation Durable Data Schema.md`：`reading.list`、`scan_verdicts`、`relations`、`events`、settings 里的 `threads`、规则、`agent`。
  - Agent State Protocol：HomeStation Goal（内置）和内置 Goal 作业的权限变化。
  - 共用样例 `doc/opendan/protocol/fixtures/site/` 加 `spider.json`。

### 4.1 SL：Spider 库

- [ ] SL1 `lib/site/types.ts`、`store.ts`：`Spider` 类型和校验，`spider.json` 的读写（含 `gardens`）。删掉 `site.json`、模板、事件相关的 key 和代码。
- [ ] SL2 `commands/site.ts`：按 §3.5 改子命令和帮助（含 `site init` 的授权）。
- [ ] SL3 `pipeline.ts`：送 Inbox 那一步（§3.6）、`hs_pending.json`、结果行的两个新 metrics、清理时避开还在待读列表里的条目（按 S0-1）。
- [ ] SL4 `site hs-sources`（§3.10）。

### 4.2 GA：花园 App

- [ ] GA1 HomeStation：`/home/<user>/garden/<AppInstanceId>/…` 的读取接口与判定（§3.4）、跨域、`POST _read`。用例覆盖：主人、受邀用户、未受邀用户、匿名（App 允许 `guest` 与不允许）、未授权的来源、登录来源。
- [ ] GA2 nfs-server：删掉 `reflow.<zone>` 根路径的个人站入口和 `/_read`，一期兜底页不动。
- [ ] GA3 `garden-template/`：由 `site-template/` 改成 `static-web` dapp 工程（§3.3），数据走接口，playwright 用例对着 `site preview` 跑。`finish_agent_tools_copy.py` 和 `build_aios` 的打包要带上它。
- [ ] GA4 `site preview` 按 §3.5 改。
- [ ] GA5 Desktop「Agent 浏览器」`site/`（§3.11）：来源和花园两块、花园列表、改授权、去 App 设置改访问范围的入口、新建向导、删除来源时列出受影响的花园。
- [ ] GA6 `site/messages.ts`：改 `ADD_SOURCE_REQUEST`、新增 `CREATE_GARDEN_REQUEST`，同一变更内改手册里的逐字引用。
- [ ] GA7 推荐来源与推荐关键词（§3.11）：清单、App 分组显示、补来源包。

### 4.3 LT：Lite 收用户自己的 `script` App（Q10）

- [ ] LT1 `product.rs` `admit_app`：owner 是安装者、Deno 入口的 `script` App 允许；别人写的照旧拒绝，加一个明确的拒绝原因。用例覆盖：自己的、别人的、Python 入口的。
- [ ] LT2 node_daemon：被准入的用户 `script` App 走 `native_app.rs` 那条路起进程、分端口、停止、升级。control-panel 安装流程和 Desktop 安装界面在 Lite 上放行它。
- [ ] LT3 在 Lite（113/114 VM 或 Desktop Lite）上装一个 `script` 形态的花园，跑通 V10。

### 4.4 HI：HomeStation 收进 Inbox

- [ ] HI1 Agent 调用的鉴权与路由（§3.6）：`api.rs` / `host.rs`，方法白名单，Agent 与主人关系的判定。用例覆盖：别人的 Agent、只读 Agent、白名单外的方法。
- [ ] HI2 `capture.put`：校验、存储、`source_paths`、去重与更正（含已收进列表的那种、关系的转移）。
- [ ] HI3 资源（按 S0-1）。

### 4.5 SR：筛选规则、扫描结论、关联与 AI Thread

- [ ] SR1 schema 4：`reading.list` 和新主键、`scan_verdicts`、`relations`、`events`、settings 里的 `threads` / 规则 / `agent`，以及 `HOMESTATION_RDB_SCHEMA_VERSION`、node_updater `readers.toml` 的 review 记录。读 `reading` 的地方（`list_reading`、窗口裁剪、`topics_for`）跟着改。
- [ ] SR2 规则的机械匹配和回填，以及它在 `run_selection` 里的位置。
- [ ] SR3 `scan.pending`、`scan.put`、`relations.put`、`events.put`，以及结论写回后的重新匹配。
- [ ] SR4 kRPC：`rules.*`、`threads.*`（含 `draft`）、`reading.list {list}`、`settings.agent`。
- [ ] SR5 Thread 的推荐向导：`threads.draft` 的模型调用和没有模型时的退路，以及首次初始化的推荐话题。
- [ ] SR6 Desktop HomeStation：“＋ AI Thread”向导、Thread 页、HomeStation 设置里的“HomeStation Agent”、Mock 数据、8 种语言的文案。
- [ ] SR7 删掉“Describe”、`map_intent`、`channel` 来源、`intents` 表，以及对应的用例和 Mock。
- [ ] SR8 用例：
  - Thread 的规则不改变默认 Feed 的收录；
  - 更正后列表里不重复、关系转到新版本；
  - 规则改 `rev` 后旧结论作废；
  - 删 Thread 不影响 `feed`。

### 4.6 OG：HomeStation Goal（内置）

- [ ] OG1 播种（§3.9）：`host/maintenance.rs` 旁边加 `seed_homestation`，播种条件、策略版本、换 Agent 后的归档；Goal 的定义（职责、`healthy_state`、约束）。
- [ ] OG2 权限：主人的 UI 会话和它的 Work 可以改内置 Goal 的作业和检查脚本（§3.9），定义仍然不能改。`state/goals.rs` 的用例跟着补。
- [ ] OG3 `goal_jobs/hs_scan/`：扫描作业程序（§3.8），连同用假的 HomeStation 和模型桩写的测试。
- [ ] OG4 `goal_checks/homestation.ts`：`sources`、`scan` 两部分（来源作业的规则沿用 `reading_site_ops/references/check.ts`；加上 `hs-sources` 的通知和扫描积压），`deno check`，并用手写的 `ctx` 走一遍各分支。
- [ ] OG5 goal skill：`spider_ops`（由 `reading_site_ops` 改来）、`inbox_scan`（新：扫描提示词怎么调、关联错了怎么办、积压怎么办）。
- [ ] OG6 真实模型回放：在 `lib_opendan/tests/goal_replay.rs` 加一个“扫描积压、规则太宽”的样例（跑法见 Goal 改进单 §11）。

### 4.7 SH：引用转发（Q7）

- [ ] SH1 `publish.share_capture {capture_id, text, full?}`：
  - `text` 必填；
  - 发出的动态是用户的话，加一张卡片（标题、摘要截到 200 字、封面缩略图、来源名、原文网址），不带 `wraps`；
  - `full: true` 时带上 `wraps`，只有用户的存储空间设置允许时才行：设置里打开了“转发时可附全文”，且已发表内容的配额够。
  - 卡片怎么表达按 HomeStation 现有的引用和链接卡片的做法定，写进协议文档。原抓取是 `local_only`，所以卡片内容要放在转发对象里。
- [ ] SH2 Desktop：“分享到我的主页”改成“引用转发”，输入框必填，“附全文”开关在允许时出现并写明占用；文案（8 种语言）。

### 4.8 MN：手册与文档

- [ ] MN1 `cmd_skills/reading_site` 拆成两份：
  - `reading_sources`：加来源、推荐来源、送进 `feed` 的规则、作业装进 HomeStation Goal；
  - `garden_build`：用户要的花园的开发、预览、打包、安装、授权、升级，引用 `buckyos_app_dev`、`buckyos_dev_release`，不重复它们的内容。
  - 同步 `default_cmd_skills`、`skill_select_rule.inc`、固定消息首行的逐字引用。
- [ ] MN2 `goal_skills/spider_ops`、`inbox_scan`（OG5）；删掉 `reading_site_ops` 里事件和补充文章那一节。
- [ ] MN3 `cmd_skills/browser` 的 `references/reading-site.md`、`ui_core` 里指向它的那一句；`buckyos_app_dev` 里补一句“Lite 只收自己的 Deno `script` App”。
- [ ] MN4 AGENTS.md：
  - “个人重排站”一行改成 Spider 库 + 花园 App（命令、`garden-template/`、PSP、HomeStation 的读取接口、受影响的手册）；
  - “Goal”一行加 HomeStation Goal（`goal_checks/homestation.ts`、`goal_jobs/hs_scan/`、`spider_ops`、`inbox_scan`）。

## 5. 顺序与并行

1. S0 先做。S0-4 的契约写完后，SL、GA、LT、HI、SR、OG、SH 可以并行。
2. SL3 依赖 HI1、HI2 的接口；HI 先给接口，SL3 可以先用桩测试。
3. GA1 依赖 S0-2、S0-3 的结论；GA3 可以先对着 `site preview` 做。
4. OG3 依赖 SR3 的接口；OG4、OG5 可以先写。
5. MN 随 SL、GA、OG 同一变更提交。
6. 画报单的 HS、TG 组依赖本单的 HI1、SR4 和 OG1。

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
- 扫描要靠 HomeStation Agent。没有 Agent 的用户只有机械规则：Thread 只按关键词，事件页是空的。
- HomeStation Goal 一个 Goal 管来源和扫描（画报单再加 Topic），共用 24 小时 200 万 token 的预算。扫描的每日上限要按 S0 和 V9 的实测定，别让它挤掉修来源的预算。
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
| Q12 | AI Thread 的第一条规则由谁拟？（HomeStation 建立时调一次模型） | 可以在首次初始化的时候通过推荐向导来创建 | 建 Thread 是一个推荐向导：模型拟出关键词、来源、判定标准，用户勾选、看到命中预览后确认；新用户第一次时向导从推荐话题开始（§3.7）。这是我的理解，见 §10.3 R4 |
| Q13 | 事件和补充文章归谁？（交给画报单的 Topic Goal） | FeedObject从inbox到待读的LLM扫描可以建立互相关联。 这个扫描按设计应该是home station的固有goal session | 扫描由 HomeStation 的内置 Goal 用作业按批做，同时产出关联和事件；HomeStation 存结论、关系、事件，花园的事件页从这里来；`_data/events.json`、`site events`、`site supplement put` 删掉（§3.8、§3.9、V8） |

### 10.3 我从答复推出来的做法（请确认）

| 编号 | 做法 | 为什么 | 不这样的话 |
| --- | --- | --- | --- |
| R1 | **原站 Spider 维护也归 HomeStation Goal**：一个内置 Goal 分 `sources`、`scan` 两项职责（画报单再加 `topics`），不另建 Spider 维护 Goal | Goal 是珍贵的资源；`self_improve` 就是一个内置 Goal 分几项职责的先例；画报单 Q9 要 Goal 能自己加来源，同一个 Goal 才能直接装作业；新用户一开始就有它，加第一个来源时不用再建 Goal | 另建一个普通的 Spider 维护 Goal（加第一个来源的 Work 建它），HomeStation Goal 只管扫描和 Topic。画报单的 Goal 加来源时，要么请用户开 Work，要么放开跨 Goal 装作业 |
| R2 | **主人的 UI 会话和它的 Work 可以改内置 Goal 的作业和检查脚本**，定义仍然不能改 | 加来源的 Work 要往 HomeStation Goal 里装作业，现在的权限不允许（`state/goals.rs:374`、`:596`）；你说过“不给内置 Goal 开特例” | 不放开，Work 只把来源包 `site source put` 进库，由 HomeStation Goal 的检查发现“有包没装”后唤醒它自己装：多一次 Activation，Work 也没法当场确认第一次同步 |
| R3 | **HomeStation Goal 放在 HomeStation 设置里指定的那个 Agent**，缺省是主人的第一个 Agent，一个用户只有一个 | 内置 Goal 现在按 Agent 播种，一个用户有几个 Agent 时会重复扫描 | 每个 Agent 都播种，各扫各的（重复花 token），或者要求一个用户只能有一个 Agent |
| R4 | **Q12 的“首次初始化时的推荐向导”**，我理解成两件事：每个 Thread 建立时都走向导（推荐规则、用户确认）；新用户第一次时，向导从推荐话题开始 | “首次初始化”可以指 Thread 第一次建立，也可以指新用户第一次使用，两种都做了 | 只在新用户第一次时有向导，以后用户自己写的 Thread 由 HomeStation 直接拟规则、不经确认 |

## 11. 实施记录

（实施时按任务编号逐条记录：改了什么、跑了什么、结果、没验什么。）
