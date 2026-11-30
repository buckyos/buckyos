# AI Topic Goal Session 与画报出版：实施 TODO

2026-11-29 立项 · 代码基线 `d3d09d3df` · 状态：**未实施，§10 有待 owner 裁决的问题**

需求来源：[BuckyOS Spider 开发纪要](<../product/agent_browser/BuckyOS_Spider_CodeAgent_开发纪要.md>)（下称“纪要”）§三.3、§四“画报出版”，[Personal Agent 如何帮用户更好地读互联网](<../product/agent_browser/buckyos的personal agent如何帮用户更好的读互联网.md>)（下称“方向”）§三、§五，以及 owner 2026-11-29 的流程图（§1.1）。

前置：[原站 Spider 与秘密花园分离 TODO](spider-garden-split-todo.md)（下称“Spider 单”）。本单要用它的：

- AI Thread、待读列表和筛选规则：SR 组。
- 主人自己的 Agent 调用 HomeStation：HI1。
- `capture.put`：HI2，用来把找到的材料送进 Inbox。

2026-11-29 Spider 单按 owner 的答复改写后，本单同步改了两处：

- 材料只进 Inbox，不直接投进 Thread。Goal 给材料打上 Topic 的标签，由 Thread 的规则收进去（Spider 单 Q4、Q5：“Agent 改的是 HomeStation 的筛选逻辑”）。
- `threads.set_filter` 改成 `rules.*`。

## 0. 怎么用这份文档

**给 owner。** §1.2 是我对原话和流程图的理解，§10 是要你定的问题，每题都有推荐。图里“总结/过滤”左边有一条没标注的输入，我理解成“上一期画报和用户在上面写的批注”，请在 Q10 确认。

**给 CodeAgent。**

- §2 是按基线核对过的事实，行号以基线为准，动手前再核对。§3 是设计，名字和字段可以调整，调整后回写本文和协议文档。跨包契约先写协议文档（S0-3）。
- §10 没有裁决的题按推荐做；裁决和推荐不同时以裁决为准，回写正文。
- 每做完一条任务，在 §11 记一行：改了什么、跑了什么、结果、没验什么。
- 遵守 [AGENTS.md](../AGENTS.md)：
  - 不做兼容实现；
  - 新依赖要 owner 确认；
  - 手册和代码同一变更；
  - 新命令要在 AGENTS.md 的手册联动表里加一行。
- **机制越少越好**：Goal 的“到点 / 有进展才醒”用已有的检查脚本和作业做，不给宿主加 Topic 专用的机制。**Goal 是珍贵的资源**：多个 Topic 默认共用一个 Goal。
- 不要提交，除非 owner 要求。

## 1. 目标

### 1.1 owner 原话与流程图（2026-11-29）

> 2）能建立AI Topic GoalSession, 为一个AI Topic定期完成出版准备并构建画报

流程图（标题“goal session，关注用户正在关注的 topic”）：

```text
topic                       注：Topic 从结果上，是一个用户与 Agent 共同维护的画布（画布组）
  ↓
判断现状
  ↓ 更新
开始更新！
  ├─► 查找已有的 FeedObject
  ├─► 扩展源 / 要求源更新
  └─► 一些搜索工作
        ↓（三路汇合）
总结 / 过滤  ◄── 用户习惯
  ↑ （左侧还有一条未标注的输入）
  ↓
把结果更新在画布上           注：用户可以选择每次一张，或则一个主题一直用一张
```

### 1.2 理解

1. **Topic 交给一个 Goal Session 持续跟进。** Topic 就是 Spider 单里的 AI Thread（一句话加过滤规则）。用户在 Thread 上点“持续跟进”，就把它交给自己的 Agent。一个 Goal 可以照看多个 Topic。
2. **每次更新走图里那条线。**
   - 判断现状：到出刊时间了吗？有新进展吗？材料值得出一期吗？
   - 三路找材料：已有的 FeedObject；扩展来源或让来源立刻同步；一次性搜索。
   - 结合用户习惯总结、筛选：优先没看过的；参考读什么多、上一期写了什么批注。
   - 更新到画布上。
3. **结果是一组用户和 Agent 共同维护的 AI Workspace 画布。** 两种模式由用户选：
   - **每次一张（按期出版）**：每期一张新画布，按日期留在目录里。旧的一期连同当时的材料和用户批注都能翻回去看。
   - **一直用一张（按事件更新）**：同一张画布上增加新进展，用户和朋友加的文字、圈画、排版不被覆盖。
4. **新找到的材料保留出处。** 做成 FeedObject 送进 HomeStation 的 Inbox，带上标签 `topic:<thread id>`。Thread 有一条按这个标签收的规则，所以材料会出现在 Thread 里。只用一次的出处，用户照样能在 HomeStation 读到。
5. **定期运行要便宜。** 判断“到没到时间、有没有新东西”由检查脚本和作业完成，不推理。只有真要出一期或更新时才唤醒 Goal。

### 1.3 名称

| 名称 | 在本单里指 |
| --- | --- |
| Topic | HomeStation 的 AI Thread（Spider 单 §3.7）：一句话、它的规则、它的待读列表 `th-<id>`。`thread.follow` 不为空表示交给了 Agent |
| 阅读 Goal | 每个 Agent 一个的 Goal：Spider 单里维护来源的那个 Goal，本单再让它照看 Topic（Q1） |
| 画报 | 一个 Topic 对应一个 AI Workspace 工作区（Q3）。“期”是其中的一张画布（每次一张），“事件画布”是一直更新的那一张 |
| 一次更新 | Goal 的一次 Activation 为某个 Topic 出一期或更新一次 |

## 2. 现状（按 `d3d09d3df` 核对）

### 2.1 Goal Session（`src/frame/lib_opendan/src`）

- **命令**：`agent-session goal create|revise|show|list|check|job|stats|skills …`（`xagent_cli.rs:2789` `cmd_goal`）。Goal 头里有 `<definition>`、`<state>`、`<jobs>`、`<budget>`、`<result_format>`（`runner/goal.rs`）。契约见 Agent State Protocol §9（检查脚本 §9.4，作业 §9.9）。
- **权限**（`state/goals.rs:365` `steers`）：
  - 只有主人、UI 会话、UI 会话亲自发起的 Work 能建立和改写 Goal；
  - Goal 自己能管自己的检查脚本和作业，但不能建立或改写 Goal；
  - Goal 派的 Work 对 Goal 只读。
- **检查脚本**：Deno，30 秒，只读，可以联网。返回 `{run, reason?, state?, notify?}`，读 `ctx.jobs` 拿到作业的 `last_run.metrics`。
- **作业**：间隔 ≥ 300 秒，超时 ≤ 600 秒，不推理，最后一行输出结果 JSON。
- **预算**：一个 Goal 24 小时 200 万 token，硬间隔 900 秒。一次 `no_action` 约 2.5–7.8 万 token（二期单 §3.1）。
- **goal skill**（`src/apps/jarvis_agent/agent/goal_skills/`）：`goal_check_script`、`goal_delivery`、`goal_upkeep`、`reading_site_ops`、`self_improve_*`。**没有跟话题、出版有关的。**
  - `goal_delivery` 说页面或 AIWS 交付物要“在 Work 里建一次，以后只更新数据”（`SKILL.md:14`）。
  - `reading_site_ops` 已有“每次 Activation 至多 3 次搜索、2 篇补充文章”的约定。

### 2.2 AI Workspace（`src/frame/aiworkspace`，websdk）

- **CLI 不能新建画布和块。** `buckyos aiws`（websdk `cli/modules/aiws.ts`）只能读、改表格和文本、`set-prop`、放控件、导入思维导图、模板、许愿格、ACL。新建要用 websdk 写 Deno 脚本：
  - 客户端是 `src/aiworkspace_client.ts`：`create`、`ensure`（按名字幂等）、`commit`（自动分块）、`assetImportObject`；
  - 写操作的构造在 `src/aiws_write.ts`；
  - 范例在 `cmd_skills/aiworkspace_template_dev/references/content.md`。
- **画布有两种。** `layout.mode` 是 `free`（块按 `placement` 摆放）或 `flow`（块按 `order_key` 排成一页）（`core/src/types.rs:938`）。画布可以放在文件夹里，例如 `/surfaces/日记/2026-11/11-13`（README 97–104）。
- **块。** 有 `richtext`、`asset`（图片 / 媒体）、`note`、`shape`、`frame`、`label`、`table`、`record`、`html`、`declarative`、`ink` 等。**没有链接卡片**：链接写成 richtext 里的 Markdown，或者自己写控件。图片的做法是 `asset.import_object` 引用已有对象，再放一个 `asset` 块。
- **模板。** `ext.create_from_template` 每次都**建一个新的工作区**（`{{params.k}}` 替换），不能往已有工作区里加。仓库里没有早报一类的模板。Desktop 新建对话框里的 `quarterly`、`film`、`longread` 是代码写的演示（`app/aiworkspace/api/demos.ts`、`ui/shell/dialogs.tsx:42`）。
- **复制。**
  - `ws.clone` 是整个工作区的副本，授权、成员、分享入口都不带过去（README 1796–1808）；
  - `tree.clone {source_id, parent_id, id_seed}` 在同一个工作区里复制子树，新 id 由种子确定（README 682）。
- **用户加的东西是独立的实体。**
  - 墨迹是 `cell view:ink`，形状是 `cell view:shape`；
  - 批注是 `buckyos.annotation`，带 `target` 和锚点；
  - 被批注指着的块删掉以后，批注还在，但锚点变成 `target_deleted`（`core/src/anchor.rs:69`）。
  - `doc.list_annotations` 可以读批注。
- **id。** `entity.create` 的 `entity_id` 由调用方给（`core/src/id.rs`，`^[a-z0-9][a-z0-9_-]{0,63}$`），所以 Agent 可以给自己的块加前缀，原地更新。
  - `created_by` 存了，但 `doc.read` 不返回。
  - `locked` 只有客户端遵守。
- **历史与分享。** 历史有 `doc.get_changes`（带 `origin: human|agent|…`）、`doc.undo`、实验性的 checkpoint。分享有 `aiws acl-edit`、`ws.issue_share`、`ws.publish`（只读公开）。Agent 建的工作区归主人（README 1561）。

### 2.3 找材料

- **没有 `search` 命令。**
  - AICC 支持模型自带的网页搜索（能力 `web_search`：`aicc_client.rs:1396`，Claude、Gemini 的映射在 `aicc/src/protocol/claude_messages.rs:892`、`provider/builtin/gemini.rs:627`），但 xllm 只能**关闭**它（`agent_tool/src/xllm.rs:1997`）。
  - Agent 浏览器可以打开搜索引擎的页面，代价是起一次浏览器。
- **单篇材料入库。** `site supplement put`（`lib/site/pipeline.ts:359` `putSupplement`）把一篇 `RawArticle` 翻译、封装成文章和 FeedObject，再挂到一个事件下面。它是本单“一次性材料”的基础。
- **已有材料。** Spider 库里有全文（`site` 命令可以读）；HomeStation 有 Inbox 和 Thread（Spider 单）。阅读习惯有三处：花园的 `reading.json`、Agent 浏览器的 `site visits`、HomeStation 的打开记录（`admission_history.opened_at`）。

## 3. 设计

### 3.1 全貌

```text
HomeStation Thread（一句话 + 过滤）──「持续跟进」──► thread.follow = {agent, mode, schedule, template, …}
                                                             │
阅读 Goal 的作业 paper scan（每 15 分钟，不推理）◄── threads.list / reading.list ──┘
   │ metrics：每个 Topic 的新条目数、上次更新、下一个出刊时间、画布上的新批注数
   ▼
检查脚本：到点了 / 有进展了 / 用户写了新批注 → run: true（reason 写明 Topic 和原因）
   ▼
Goal Activation（goal skill topic_desk），对每个到期的 Topic：
   判断现状 ─► 找材料（已有 FeedObject │ 让来源同步 / 请求加来源 │ 一次性搜索 → site capture → capture.put）
            ─► 总结 / 过滤（没看过的优先、阅读习惯、上期批注、Topic 偏好）
            ─► paper issue put（每次一张）或 paper update（一直用一张）
            ─► 记录 topics/<id>/log.jsonl，至多一条通知（带画布链接）
```

### 3.2 Topic 与 Goal（Q1、Q2）

**Topic 记在 HomeStation 的 Thread 上**，交给 Agent 的设置写在 `thread.follow` 里：

```json
{ "agent": "<Agent DID>", "mode": "issue|living", "schedule": { "cron": "0 7 * * *", "timezone": "America/Los_Angeles" },
  "template": "morning|season", "prefs": "<用户补充的一句话，可空>", "paper": { "workspace_id": null },
  "since": 1764000000000 }
```

- `living` 模式没有 `schedule`。`paper.workspace_id` 由 Goal 第一次出版时写回（`threads.set_follow`）。
- 用户在 Thread 页改设置或停止跟进时，HomeStation 直接改这个字段。Goal 下一次扫描就能看到，不用给 Agent 发消息。

**阅读 Goal**：每个 Agent 一个，就是 Spider 单里维护来源的那个 Goal，本单给它加一项职责“照看交给我的 Topic”。

- 它自己的作业 `paper scan` 列出 `follow.agent` 是自己的 Thread，所以 Topic 加进来、删掉都不用改写 Goal。
- 用户从没接过来源、Agent 也还没有这个 Goal 时，HomeStation 给这个 Agent 的默认会话发一条固定消息 `Please follow my topics.`（字段 `Thread`、`Mode`）。
  - UI 会话按 `goal_handover` 建立阅读 Goal：定义、检查脚本、作业 `paper scan`、goal skill `topic_desk`。
  - Goal 已经存在、但还没有 `topic_desk` 时，UI 会话 `revise` 它，加上这一项。
- 让来源立刻同步就是跑自己的作业 `agent-session goal job run src-<source> --wait`，不用跨 Goal 的权限。
- **Goal 第一次照看一个 Topic 时，给它的 Thread 加一条规则** `{ list: "th-<id>", when: { tags_any: ["topic:<id>"] } }`，用 Spider 单的 `rules.put`。以后自己找到的材料打上这个标签，就会进 Thread。
- Goal 也可以按用户的反馈（Thread 上被移除的条目、批注里说“这类不要”）改写这个 Thread 的规则，先 `rules.test` 看会命中什么再写。这就是 owner 说的“Agent 改的是 HomeStation 的筛选逻辑”。

### 3.3 一次更新

对每个到期的 Topic，按顺序：

1. **判断现状。**
   - 读 `topics/<id>/TOPIC.md`（原句、用户说过的偏好和要求）、`log.jsonl` 的最后几条，以及 `paper scan` 的 metrics。
   - 每次一张：这一期的时间到了，但材料不够（没有没看过的新条目，搜索也补不出两条以上值得读的），就跳过这一期。`log.jsonl` 记 `skipped` 和原因，不建画布，不通知。
   - 一直用一张：新条目里没有真正的新进展（只是重复报道），就不更新。
2. **找材料**（三路，按成本从低到高，够了就停）：
   1. **已有 FeedObject**：
      - `reading.list {list: "th-<id>"}` 看这个 Thread 的条目和是否打开过；
      - `inbox.search` 查还没进任何列表的候选（Spider 单 §3.6 的白名单之外，本单再加的方法，见 HS2）；
      - 需要全文时，从 Spider 库读文章（`site` 命令）。
      - 先用没看过的；解释来龙去脉时可以引用读过的。
   2. **扩展源、要求源更新**：
      - 某个来源上次同步早于一个周期的一半，就 `goal job run src-<source> --wait`。
      - 发现值得长期跟的来源（比如一直跟这支球队的记者）时，按 Q9 处理。
   3. **一次性搜索**：
      - 搜索按 Q5 的做法，找到的网页用 `site capture <url> --tags topic:<thread id>` 收进来：取页面、提取正文、翻译、封装成 FeedObject，`capture.put` 送进 Inbox。Thread 的规则按标签把它收进 Thread（§3.2）。
      - 上限：每次更新至多 3 次搜索、收 3 篇，常量写在 skill 里。
      - 只收公开页面，不绕付费墙和登录墙，规则同 `reading_site`。
3. **总结 / 过滤。**
   - 输入：材料、Topic 偏好、用户习惯（HomeStation 打开记录、花园 `reading.json` 的画像），以及最近两期画布上用户写的批注（`paper notes`）。用户在批注里问的问题，这一期有答案就回应，没有就写“还没有新消息”。
   - 输出：一份 issue JSON（§3.5），以及一份写给自己的分析 `topics/<id>/issues/<key>.md`。纪要说“Agent 写的分析可以作为工作文档保存”，就是这一份。
4. **更新画布**：`paper issue put` 或 `paper update`（§3.4、§3.5）。
5. **记录与通知。**
   - 在 `log.jsonl` 追加 `{key, at, mode, canvas, objects:[…], searches, captured, tokens?, skipped?}`。
   - 每次一张：每期一条通知（`agent-session notify send --key "paper:<thread>:<key>" --url <画布链接>`）。
   - 一直用一张：只在 Goal 判断是重要进展时通知，一天至多一条（Q10）。

### 3.4 画报的载体（Q3、Q7）

- **一个 Topic 一个工作区。** 由 `paper init` 建立（`ws.ensure`，名字是 `paper-<thread id>`，归主人），标题用 Thread 的短名。分享沿用 AIWS 已有的做法，`paper` 不碰 ACL。所以朋友被邀请一次以后，每一期都看得到。
- **每次一张。**
  - 每期一张画布，`/surfaces/期刊/<yyyy-mm>/<dd>-<slot>`，画布 id 是 `iss-<yyyymmdd>-<slot>`（`slot` 来自 cron 的时刻，如 `0700`）。文件夹树就是目录。
  - 画布从工作区里一张隐藏的“版式”画布 `tree.clone` 出来，再填块。
  - 期里的内容是**当时的拷贝**：标题、摘要、要点、配图，外加每条的 `object_id` 和原文网址。原报道以后改稿，生成的是新对象，旧的一期不受影响。
- **一直用一张。**
  - 一张画布 `/surfaces/<短名>`，id `living`。Agent 只动自己建的块（id 前缀 `ag-`）。
  - 新进展是一个新的“更新段”（`ag-u<n>-…`）。按时间排（Q7）；画布开头有一块“最新进展”摘要，原地改写。
  - 自己的块被用户挪过位置，只改内容不改位置。
  - 有批注指着的块不删：需要撤下时，原地改成“已更正 / 已过时”的说明。
  - 用户和朋友建的块、墨迹、批注一律不碰。
- **块的组成**（每条材料）：
  - 一个 `richtext` 块：标题写成链接、`来源 · 日期`、两三句要点、“为什么选它”一行；
  - 有图就加一个 `asset` 块，引用 Spider 库里图片的 `cyfile`（`asset.import_object`，不重传，S0-2 验证）。
  - Agent 的分析是单独一个 `richtext` 块。
- **`free` 还是 `flow`**：S0-2 在手机宽度下比较读、圈画、批注三件事后定。我倾向 `flow`：手机上读起来顺，块的顺序由 `order_key` 决定，Agent 不用算坐标。前提是 `flow` 页上能画墨迹、能批注。
- **幂等。**
  - 每次一张时，同一个 `key` 再 `put` 一次，是改同一张画布里 `ag-` 的块，不会多出一张。
  - 一直用一张时，`update` 带 `key`，已经记在画布元数据里的 `key` 再来一次什么都不做。调度重试、Goal 重启后重做都靠这个。

### 3.5 `paper` 命令（Q4）

`src/tools/buckyos-agent/commands/paper.ts`，用 websdk 的 AIWS 客户端，写法和输出约定同 `site`：stdout 最后一行是 AgentToolResult，作为作业运行时是结果行。

| 子命令 | 作用 |
| --- | --- |
| `paper init <thread> --template <morning\|season> [--title ..]` | 建立或找到工作区，装版式画布，把 `workspace_id` 写回 `thread.follow` |
| `paper issue put <file>` | 每次一张：按 issue JSON 建或改这一期 |
| `paper update <file>` | 一直用一张：追加一个更新段，改“最新进展” |
| `paper notes <thread> [--since <ms>] [--issues 2]` | 最近几期（或事件画布）上用户加的批注、便签、墨迹附近的文字，带锚定的块和时间 |
| `paper ls <thread>`、`paper show <thread> <key>` | 列出各期 / 更新；看一期用了哪些对象 |
| `paper scan` | 作业用：列出交给本 Agent 的 Thread，算每个的新条目数、上次更新、下一个出刊时间、新批注数，写进结果行的 `metrics` |

issue JSON：

```json
{ "thread": "th-…", "key": "20261130-0700", "title": "…", "lead": "<一段导语>",
  "sections": [ { "id": "s1", "title": "…", "analysis": "<Markdown，可空>",
                  "items": [ { "object_id": "cyfeed:…", "url": "https://…", "title": "…", "source": "…", "published_at": 0,
                               "points": "…", "why": "…", "image": "cyfile:…" } ] } ] }
```

`update` 用同一个形状，`key` 是这次更新的短名，`sections` 通常只有一段。

**版式**在 `src/tools/buckyos-agent/paper-templates/<template>/`，做法同 `site-template/`：一份 JSON 写明画布模式、各段的块怎么排、标题和日期的格式、语言，随 `buckyos-agent` 分发。Agent 要改版式时复制一份到 Goal 工作区，用 `--template-dir` 指定。

### 3.6 首批模板与入口（Q6、Q8）

| 模板 | 模式 | 参数（来自 Thread 和 `follow`） |
| --- | --- | --- |
| `morning` 阅读早报 / 晚报 | 每次一张 | 出刊时间（cron + 时区）、偏好一句话。一期 3–4 段、每段 2–5 条 |
| `season` 赛季 / 事件画报 | 一直用一张 | 偏好一句话。开头“最新进展”，下面按时间排的更新段 |

入口：

- **HomeStation 的 Thread 页**（本单做）：页头加“持续跟进”，打开一张单页：
  - 选模式：“每天几点出一期”或“有进展就更新同一张”；
  - 交给哪个 Agent：只有一个时不显示；
  - 一句补充偏好。
  - 保存就写 `thread.follow`。之后 Thread 页显示“最新一期 / 上次更新”和链接，“停止跟进”清掉 `follow`（已有的画报保留）。
- **在对话里说**（本单做）：比如“每天早上 7 点给我一份关于 X 的早报”。UI 会话用 HomeStation 的 `threads.create` + `threads.set_follow` 建 Thread 并交给自己，再按 §3.2 确认阅读 Goal 在。需要把这两个方法加进 Agent 白名单（HS2），`ui_core` 里加一句做法。
- **AI Workspace 新建对话框里的“画报”**：不在本单（Q8）。

### 3.7 阅读 Goal 的检查与作业

- **作业 `paper-scan`**：每 15 分钟一次，跑 `paper scan`，不推理。安装目录里放一份写明用途的 README（空目录装不成作业）。
- **检查脚本**（范本在 `goal_skills/topic_desk/references/check.ts`，Agent 可以改）：按 `metrics` 判断，满足任一条就 `run: true`，`reason` 写 Topic 和原因。
  - 每次一张：这一期的时刻已过、`log.jsonl` 里没有这个 `key`，且离出刊时刻不到 2 小时（过了太久就记“错过”，不补出）。
  - 一直用一张：新条目 ≥ 3，或 ≥ 1 且距上次更新满 24 小时。
  - 画报上有用户新写的批注（每个 Topic 一天至多因此醒一次）。
  - 常量写在脚本开头。
- **和来源的检查合在一份脚本里**：Spider 单的来源检查在 `reading_site_ops/references/check.ts`。一个 Goal 只有一份检查脚本，两份范本要能拼在一起：按职责分成两个函数，各自返回理由，再合并。
- **预算。** 一期早报的 token 由 S0-1 实测。Goal 的周期预算不够同时跑几份日报时，`goal_upkeep` 照常处理（降频、少搜），不加机制。

### 3.8 手册

- **goal skill `topic_desk`**（新）：
  - 图里那条线就是它的正文（§3.3）；
  - 材料怎么选、怎么写要点和“为什么选它”；
  - 一直用一张时哪些块能动（§3.4）；
  - 什么时候跳过；
  - 搜索和收录的上限；
  - 通知规则；
  - 检查脚本范本。
  - 首次为一个 Topic 出版时先 `paper init`，第一期之后的 Activation 只用命令。这就是“早期运行准备好重复交付”。
- `goal_delivery`：AIWS 画报不再要求先开 Work 建，改为指向 `paper`。
- `ui_core`：“想持续看某件事 / 要一份报”的做法（§3.6 对话入口）。
- `reading_site_ops`（Spider 单改过的版本）：说明同一个 Goal 还可能照看 Topic，检查脚本是两部分合并的。
- AGENTS.md 联动表加一行：`paper` 命令、`paper-templates/`、Topic 的契约，对应受影响的 `topic_desk`、`goal_delivery`、`ui_core`。

## 4. 任务

### 4.0 S0：试做与契约（先做）

- [ ] S0-1 **手工出一期**：在本机 Zone 上用一个真实的 Thread（Spider 单 V1 的那个），在 Work 里按 §3.3 手工走一遍（命令可以先用手写的 Deno 脚本代替），记录：
  - token、耗时、搜索次数；
  - 哪一步最贵；
  - 用了哪些已有对象。
  据此定 §3.3、§3.7 的常量，写进 §11。
- [ ] S0-2 **AIWS 实测**（手机宽度，Chromium）：
  - `flow` 和 `free` 两种画布上读、画墨迹、批注各一次；
  - 同一工作区里 `tree.clone` 一张版式画布；
  - `asset.import_object` 引用 reflow 桶里图片的 `cyfile`（和 Spider 单 S0-1 是同一个问题，可以一起验）；
  - 删掉一个被批注指着的块，看批注怎么显示。
  结论定 §3.4 的画布模式。
- [ ] S0-3 **契约**：
  - 新写 `doc/opendan/protocol/Topic Paper Protocol.md`：`paper` 子命令、issue JSON、画布和块的 id 约定、一直用一张时的规则、`log.jsonl`、`paper scan` 的 metrics；
  - HomeStation 协议文档加 `thread.follow`、`threads.set_follow`、`inbox.search` 和白名单的变化。

### 4.1 PC：`paper` 命令

- [ ] PC1 命令骨架、帮助、输出与退出码（同 `site`）；AIWS 客户端的薄封装，测试用假的客户端（做法同 `lib/site/testing.ts`）。
- [ ] PC2 `paper init`：`ws.ensure`、装版式画布、写回 `follow.paper`。
- [ ] PC3 `paper issue put`：`tree.clone`、按版式填块、图片、幂等。
- [ ] PC4 `paper update`：更新段、“最新进展”、只动 `ag-` 块、有批注的块不删、按 `key` 幂等。用例覆盖：用户挪过的块、用户自己加的块、被批注指着的块。
- [ ] PC5 `paper notes`、`paper ls`、`paper show`。
- [ ] PC6 `paper scan`，以及作为作业时的结果行。
- [ ] PC7 `paper-templates/morning`、`season`，加上 `finish_agent_tools_copy.py` 和 `build_aios` 的打包。
- [ ] PC8 在本机 Zone 上跑一次真实写入：两期早报，加一张事件画布的两次更新，把 Desktop 截图存进 §11。

### 4.2 FD：找材料

- [ ] FD1 `site capture <url|file> [--tags a,b] [--no-translate]`：
  - 普通请求取页面，用 `ctx.blocks` 加一段通用的正文定位（取文字最多的那块）提取；取不到就返回 `program`，让 Agent 改用浏览器取了再给 `--file`。
  - 存成 `_found` 来源下的文章，含 FeedObject，`--tags` 写进 FeedObject 的 `tags`；然后 `capture.put` 送进 Inbox。
  - 和 `site supplement put` 共用 `putSupplement` 的翻译、封装那一段。
- [ ] FD2 搜索（Q5）：按裁决实施。推荐的做法要在 `agent_tool/src/xllm.rs` 加一个开启 `web_search` 的选项，并在 xllm 手册里说明哪些模型支持。按 AICC“不自动换模型”的原则，模型不支持时直接报错，不换模型。
- [ ] FD3 请求加长期来源（Q9）：推荐复用升级请求，`topic_desk` 里写明格式。

### 4.3 HS：HomeStation 一侧

- [ ] HS1 Thread 页的“持续跟进”单页、`follow` 的显示（最新一期、上次更新、链接）、停止跟进；Mock 和 8 种语言的文案。
- [ ] HS2 kRPC `threads.set_follow`、`inbox.search {query, since, limit}`；Agent 白名单加 `threads.create`、`threads.set_follow`、`inbox.search`。
- [ ] HS3 没有阅读 Goal 时的固定消息：从 Desktop 发到 Agent 的默认会话，做法参考 `agent-browser/conversation/session.ts` 的 `sendToBrowserSession`。消息首行逐字写进 `ui_core` 和 `goal_handover` 的相应位置。

### 4.4 TG：阅读 Goal

- [ ] TG1 goal skill `topic_desk`（§3.8），连同检查脚本范本、issue JSON 的完整样例。按 Goal 改进单的经验，弱模型对 skill 中段的格式要求执行差，结尾放一张“提交前再看一遍”的清单。
- [ ] TG2 检查脚本范本：和 `reading_site_ops` 的范本按职责拆成函数后合并；`deno check` 通过，并用手写的 `ctx` 走一遍各分支。
- [ ] TG3 `goal_handover` / UI 会话建立和改写阅读 Goal 的做法：加 `topic_desk`、装 `paper-scan`、合并检查脚本。
- [ ] TG4 真实模型回放：在 `lib_opendan/tests/goal_replay.rs` 加两个样例：
  - 到点出一期，有材料；
  - 到点但没有新东西，应该跳过。
  跑法见 [Goal 改进单](opendan-goal-session-improve-todo.md) §11。注意给 shell 加桩（`tests/common/replay.rs` 已经有 crontab、sudo 等的桩），别让样例在本机真实环境里装定时任务。

### 4.5 MN：手册

- [ ] MN1 `topic_desk`、`goal_delivery`、`ui_core`、`reading_site_ops` 按 §3.8 改。
- [ ] MN2 AGENTS.md 联动表加一行。

## 5. 顺序与并行

1. S0-2、S0-3 和 PC 组现在就能做，不依赖 Spider 单。PC 的测试用假客户端，PC8 要本机 Zone。
2. S0-1 要一个真实的 Thread，等 Spider 单的 HI、SR 至少能跑通 V1。
3. HS 组在 Spider 单 SR5 之后做（`threads.*`、`rules.*` 和白名单在那里）。
4. FD1 依赖 Spider 单 SL 组的 Spider 库和 HI2 的 `capture.put`；FD2 独立。
5. TG 最后做，需要 PC、HS、FD1 都能用。

## 6. 验收

取自纪要 §5。先用可控的来源样本重放，再用真实来源。

| 编号 | 场景 | 可观察结果 |
| --- | --- | --- |
| V1 | 两份画报、一个事件（纪要原场景） | 早报第一期上写一条批注；第二期出版后从目录重开第一期，内容和批注都还在，原报道改稿也不影响它。事件画报上人工加一段文字和一个圈画，再触发一次更新和一次重试：人工内容都在，事件画布接着往下写，同一期、同一次更新都没有重复 |
| V2 | 新发现无需先订阅 | 给 Topic 一个库存材料回答不了的问题（写在批注里）。Goal 搜到一次性来源，保留出处，在下一期里回答并引用；这篇出现在 Thread 里。来源列表没有新增，除非按 Q9 请求并得到同意 |
| V3 | 持续找新 | 来源新增一篇匹配的文章：Thread 里先出现，到下一个出刊时刻进了早报。Goal 重启后照常出下一期，不补发、不重复 |
| V4 | 不值得出刊 | 到点时没有新材料：不建画布、不通知，`log.jsonl` 和 Goal 报告里写明原因 |
| V5 | 成本 | 两次出刊之间只有检查脚本和 `paper scan` 在跑，不推理。从运行记录抽查：每期多少 token、几次搜索、哪些步骤调了模型 |
| V6 | 共同维护 | 画报邀请一位朋友：每一期朋友都能打开，朋友加的内容在下一次更新后还在 |

## 7. 验证命令与 DV 注意

- `src/tools/buckyos-agent` 下：`deno test -A lib/ commands/`（含 `paper` 的测试）；`deno check` 检查脚本范本。
- `cargo test -p libopendan --lib skills`；改了内置 behavior 要确认 `behaviors/*.toml` 都能解析。真实模型回放：`cargo test -p libopendan --test goal_replay -- --ignored --nocapture --test-threads=1 <case>`。
- AIWS：`cargo test -p aiworkspace -p aiworkspace-core -- --test-threads=1`（在 `src/` 下）。Desktop 打开画布做 V1 的截图对照，手机宽度。
- HomeStation：`cargo test -p homestation`、Desktop `homestation*.spec.ts`。
- 真实 Zone：本机 Zone 或 PVE 上的 ssotest 环境。改了 `buckyos-agent` 要重建 aios 镜像，改了 Jarvis 包里的手册要重新打包（AGENTS.md）。V1 的“改稿”用可控的本机来源替身（`test/agent_browser_dv/`）制造。

## 8. 已知风险

- Goal 24 小时 200 万 token 的预算：一个 Agent 照看几份日报时可能不够。先靠 S0-1 的数字和 `goal_upkeep` 降频，需要时再请 owner 定预算。
- 搜索依赖模型自带的网页搜索，不是每个 Provider 都有。没有时只剩“已有材料”和“让来源同步”两路，`topic_desk` 要写明这种情况怎么报告。
- 用户正在编辑画布时 Agent 提交，会冲突。`paper` 冲突时重读再改，三次不成就留到下一次，不覆盖。
- 一期画布里有原文的摘要和配图。画报分享给朋友时，这些也一起给了朋友。登录来源的材料默认不进画报（`topic_desk` 写明），其余按方向文档“可以分享给朋友”处理。
- `created_by` 读不到，区分 Agent 的块和用户的块只靠 id 前缀。用户复制一个 `ag-` 块会得到新 id，不受影响；但用户在 Agent 的块里改了字，下一次更新会覆盖这处修改，`topic_desk` 要写明只改“最新进展”和新的更新段，旧段不回头改。

## 9. 不在本单

- 工作日程 / 项目画报（要读邮件、日程，方向 §三）、学习日报和“每日一测”。
- AI Workspace 新建对话框里的“画报”入口（Q8）。
- 把一期画报发到 HomeStation 动态（HomeStation 已经能发 AIWS 工作区，以后接上即可）。
- 一个 Topic 交给多个 Agent。
- 多来源事件页模板（属于花园，见 Spider 单 §9）。
- 自动归并事件、为事件找后续报道。Spider 单 Q13 推荐把它们交给本单的 Topic Goal：owner 同意的话，在 `topic_desk` 里加一节、在 FD 组加一条任务（写 `events.json` 和 `site supplement put`），不另起机制。

## 10. 待 owner 裁决

| 编号 | 问题 | 推荐 | 另一种做法 |
| --- | --- | --- | --- |
| Q1 | Topic 和 Goal 怎么对应？ | 每个 Agent 一个阅读 Goal，同时维护来源（Spider 单）和照看所有交给它的 Topic。“让来源同步”就是跑自己的作业，不需要跨 Goal 的权限。Topic 多、预算不够时再按需要拆一个出去 | 每个 Topic 一个 Goal：互不影响，但 Goal 数量多，而且要让一个 Goal 能跑另一个 Goal 的作业 |
> 原则上，复杂的topic有一个自己独立的goal , 简单的topic共用一个goal. 先做共用的模式吧
| Q2 | Topic 记在哪里？ | 记在 HomeStation 的 Thread 上，交给 Agent 的设置也在那里（`thread.follow`），Goal 定时去读。增删 Topic 不用改写 Goal | 记在 Goal 的工作区里（`topics/*.json`），每次增删都要 UI 会话改写 Goal |
> 按推荐
| Q3 | 画报放在哪里？ | 一个 Topic 一个 AIWS 工作区，每一期是其中一张画布，按日期放在文件夹里。分享设置一次，所有期都生效 | 每一期一个工作区（`ws.clone` 或模板）：每期最独立，但每期都要重新分享，目录要另做 |
> 这个看画报模版。但可以把私人画报，工作画报，传统报纸画报（阅读画报）都独立工作区
| Q4 | 写画布用什么？ | 新增共用命令 `paper`（§3.5），所有 Topic 和 Agent 共用，有测试 | 照 `goal_delivery` 现在的说法，每个 Goal 首次运行时自己写 Deno 脚本：零新代码，但每个 Agent 写出来的不一样，没有测试 |
> 不要增加命令，用aiws的相关命令
| Q5 | 一次性搜索怎么做？ | 给 xllm 加开启 `web_search` 的选项，用模型自带的网页搜索，便宜、不开浏览器；只在支持的模型上可用 | Agent 浏览器打开搜索引擎的结果页：哪里都能用，但每次都起浏览器，可能被搜索引擎拦。也可以两种都要，前者优先 |
> agent尽力搜索，保底就是用无头浏览器
| Q6 | 首批模板？ | 早报（每次一张）和赛季 / 事件画报（一直用一张），两种模式各一个 | 只做早报，事件画报以后再做 |
> 按你的推荐
| Q7 | 一直用一张时，Agent 能动哪些？新进展排在哪？ | 只动自己建的块，有批注指着的块不删只标注，用户的内容一律不碰；新进展按时间往下接，开头一块“最新进展”原地改写 | 新进展插在最上面（像时间线倒序），用户挪过的块位置会被挤开 |
> 都可以修改，不限制
| Q8 | 入口？ | 本单做 HomeStation 的 Thread 页和对话。AI Workspace 新建对话框的“画报”以后做 | 本单三个入口都做 |
> 按建议
| Q9 | Goal 发现值得长期跟的来源时，能自己加吗？ | 不能，按“新来源是升级”的现有规则提一次升级请求，主人点“升级”后由 Work 接入。加来源会长期花翻译 token，而且纪要的验收要求“只有被选为持续跟踪的来源才新增订阅” | 允许 Goal 自己接入（每周至多一个），在报告和通知里告诉主人 |
> 能。不过会给用户一个通知，用户不满意可以删除
| Q10 | 图里“总结/过滤”左边那条没标注的输入是什么？一直用一张的事件画报要不要通知？ | 我理解成“上一期画报和用户写的批注”，已经设计进 §3.3 第 3 步。事件画报只在 Goal 判断是重要进展时通知，一天至多一条；早报每期一条 | 左边是别的输入（请写明）；事件画报每次更新都通知，或者从不通知 |
> 那个是输出，扩展搜索找到的FeedObject可以进标准的feedobject inbox
## 11. 实施记录

（实施时按任务编号逐条记录：改了什么、跑了什么、结果、没验什么。）
