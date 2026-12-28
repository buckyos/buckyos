# AI Topic Goal Session 与画报出版：实施 TODO

2026-11-29 立项 · 代码基线 `d3d09d3df` · 状态：**2026-11-30 已实施，未提交（§11）。** owner 已于 2026-11-29 答复 Q1–Q10 和 R1–R3（§10）；实施中替 owner 定的 J1–J12 待确认（§11.2）

需求来源：[BuckyOS Spider 开发纪要](<../product/agent_browser/BuckyOS_Spider_CodeAgent_开发纪要.md>)（下称“纪要”）§三.3、§四“画报出版”，[Personal Agent 如何帮用户更好地读互联网](<../product/agent_browser/buckyos的personal agent如何帮用户更好的读互联网.md>)（下称“方向”）§三、§五，以及 owner 2026-11-29 的流程图（§1.1）。

前置：[原站 Spider 与秘密花园分离 TODO](spider-garden-split-todo.md)（下称“Spider 单”）。本单要用它的：

- AI Thread、待读列表、筛选规则：SR 组。
- 主人自己的 Agent 调 HomeStation：HI1。
- `capture.put`：HI2，把材料送进 Inbox。
- 两个 Goal、主 Agent、Goal 权限的两处改动：OG 组。本单给 HomeStation Goal 加一项职责 `topics`。

## 0. 怎么用这份文档

**给 owner。** §1.2 是按你的答复改写后的理解，§10 是你的原话和我怎么落实的。

只有一条是按答复再推一步、没有单独问过的：HomeStation Goal 自己加长期来源时，来源包由 Spider 维护 Goal 安装，装好后它通知用户（§3.3）。

**给 CodeAgent。**

- §2 是按基线核对过的事实，行号以基线为准，动手前再核对。
- §3 是设计，名字和字段可以调整，调整后回写本文和协议文档。跨包契约先写协议文档（S0-3）。
- §10 已全部定案。
- 每做完一条任务，在 §11 记一行：改了什么、跑了什么、结果、没验什么。
- 遵守 [AGENTS.md](../AGENTS.md)：不做兼容实现；新依赖要 owner 确认；手册和代码同一变更；`buckyos aiws` 的新子命令、AIWS 的新方法要同步 AIWS 一行受影响的手册。
- **不新增命令**（Q4）：画布全部用 `buckyos aiws` 写，缺的补成它的子命令。到期判断由检查脚本和作业完成，不给宿主加 Topic 专用的机制。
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
  ├──► （左侧）扩展搜索找到的 FeedObject 进标准的 FeedObject Inbox（owner 答复 Q10：这一条是输出）
  ↓
把结果更新在画布上           注：用户可以选择每次一张，或则一个主题一直用一张
```

### 1.2 理解（按 owner 答复改写）

1. **Topic 交给 Goal 持续跟进**（Q1、R1）。
   - Topic 就是 Spider 单里的 AI Thread：一句话、规则、它的待读列表。用户在 Thread 上点“持续跟进”，就交给 Agent。
   - 原则上，复杂的 Topic 有自己的 Goal，简单的共用一个。**这一轮只做共用**：共用的就是 HomeStation 内置 Goal（用户主 Agent 里的 Goal Session），本单给它加 `topics` 职责。
   - 原站来源由独立的 Spider 维护 Goal 管。
2. **每次更新走图里那条线**：判断现状 → 三路找材料 → 结合用户习惯总结、筛选 → 更新画布。三路是：
   - 已有的 FeedObject；
   - 扩展来源（Goal 可以自己加长期来源，加了就通知用户，用户不满意可以删，Q9），或者让来源立刻同步；
   - 一次性搜索：Agent 尽力搜，保底用无头浏览器（Q5）。
3. **扩展搜索找到的 FeedObject 进标准的 Inbox**（Q10）。它们和 Spider、推送来的对象一样过筛选规则；Goal 给它们打上 Topic 的标签，Thread 的规则就把它们收进来。只用一次的出处，用户照样能在 HomeStation 读到。
4. **结果是一组用户和 Agent 共同维护的 AI Workspace 画布**，两种模式：
   - **每次一张**：每期一张新画布，按日期留在目录里，旧的一期连同当时的材料和用户批注都能翻回去看。
   - **一直用一张**：同一张画布上增加新进展。
   - 画布上的东西 Agent 都可以改，不设限制（Q7）。
   - 工作区按画报的种类分：私人、工作、阅读画报各自独立，具体怎么放由画报模板决定（Q3）。
5. **画报模板是 AIWS 模板包**（R3），`buckyos aiws` 要能用模板在已有的工作区里建画布。**写画布只用 `buckyos aiws`**（Q4、R2），缺的子命令补上。
6. **定期运行要便宜。** 判断“到没到时间、有没有新东西”由检查脚本和作业完成，不推理。只有真要出一期或更新时才唤醒 Goal。

### 1.3 名称

| 名称 | 在本单里指 |
| --- | --- |
| Topic | HomeStation 的 AI Thread（Spider 单 §3.7）。`thread.follow` 不为空，表示交给了 Agent |
| HomeStation Goal | Spider 单的内置 Goal，在用户的主 Agent 里（Spider 单 §3.9）。职责有 `scan`，本单加 `topics` |
| Spider 维护 Goal | Spider 单的普通 Goal，管来源。本单只用它的作业，并请它安装 HomeStation Goal 放进来的来源包 |
| 画报模板包 | 一个 AIWS 模板包（`aiws-manifest.json` 的 `workspace_templates`），里面每个模板是一张版式画布。首批是 `morning` 和 `season`（§3.5） |
| 画报工作区 | 按种类分的 AI Workspace 工作区：阅读画报、工作画报、私人画报。一个 Topic 在其中占一个文件夹 |
| 一次更新 | Goal 的一次 Activation 为某个 Topic 出一期，或更新一次 |

## 2. 现状（按 `d3d09d3df` 核对）

### 2.1 Goal Session（`src/frame/lib_opendan/src`）

- **命令**：`agent-session goal create|revise|show|list|check|job|stats|skills …`（`xagent_cli.rs:2789` `cmd_goal`）。Goal 头里有 `<definition>`、`<state>`、`<jobs>`、`<budget>`、`<result_format>`（`runner/goal.rs`）。契约见 Agent State Protocol §9（检查脚本 §9.4，作业 §9.9）。
- **权限**（`state/goals.rs:365` `steers`）：
  - 只有主人、UI 会话、UI 会话亲自发起的 Work 能建立和改写 Goal；
  - Goal 能管自己的检查脚本和作业，不能建立或改写 Goal，也不能碰别的 Goal 的作业；
  - 内置 Goal 的作业和检查脚本只有主人和 Goal 自己能改（`:374`、`:596`）。
  - Spider 单 OG2 放开两处：主人的 UI 会话和 Work 可以改内置 Goal 的作业和检查脚本；同一个 Agent 的 Goal 可以触发别的 Goal 的作业。
- **内置 Goal 分职责的先例**是 `self_improve`（`host/maintenance.rs`）：每项职责一份 goal skill，检查脚本按职责判断，Activation 的理由写明是哪项。
- **检查脚本**：Deno，30 秒，只读，可以联网，返回 `{run, reason?, state?, notify?}`，读 `ctx.jobs` 拿到作业的 `last_run.metrics`。
- **作业**：间隔 ≥ 300 秒，超时 ≤ 600 秒，最后一行输出结果 JSON；可以调模型，用量记进 Goal 的预算。
- **预算**：一个 Goal 24 小时 200 万 token。一次 `no_action` 约 2.5–7.8 万 token（二期单 §3.1）。
- **goal skill**：没有跟话题、出版有关的。`goal_delivery` 说 AIWS 交付物“在 Work 里建一次，以后只更新数据”（`SKILL.md:14`）。

### 2.2 AI Workspace（`src/frame/aiworkspace`，websdk）

- **`buckyos aiws`（websdk `cli/modules/aiws.ts:1793` `createAiwsModule`）能做的**：
  - 读：`info`、`ls`、`find`、`grep`、`stat`、`cat`、`read`、`resolve`、`sql`；
  - 写：`table *`、`text append|replace|rm`、`mv`、`rename`、`set-prop`；
  - 控件：`place`、`controls`、`import`（只导思维导图）、`export`；
  - 库：`library list|install <file.pikg>|remove|bundle`；
  - 模板：`template list|create|export`；
  - 许愿格执行器：`run-*`；
  - 权限：`acl`、`acl-edit`（含按路径授权 `set @grp <path> --allow …`）。
- **它不能新建工作区、文件夹和块，不能列批注。** 这些在 RPC 里都有：`ws.ensure`（按名字幂等）、`entity.create`（`entity_id` 由调用方给，`core/src/id.rs`）、`asset.import_object`、`doc.list_annotations`。websdk 的客户端是 `src/aiworkspace_client.ts`，写操作的构造在 `src/aiws_write.ts`。
- **模板只能新建工作区。**
  - 模板是控件包里的快照：`templates/<id>/snapshot.json`、`objects/`、`chunks/`，清单在 `aiws-manifest.json` 的 `workspace_templates`，参数用 `{{params.<k>}}`。
  - `ext.create_from_template`（`server/src/ext.rs:233`）**总是载入成一个新的工作区**，README 明说“never merged into an existing one (out of this phase)”，也不重映射 id。
  - 模板库是每个用户自己的（`store/src/library.rs` 的 `library_templates`），装 `.pikg` 才有（`ext.install`），没有系统预装的包。
- **复制子树**有 `tree.clone {source_id, parent_id, id_seed}`：新 id 由种子确定（README 682），在同一个工作区里用。
- **画布有两种。** `layout.mode` 是 `free` 或 `flow`（`core/src/types.rs:938`）。画布可以放在文件夹里（README 97–104）。
- **块。** 有 `richtext`、`asset`、`note`、`shape`、`frame`、`label`、`table`、`html`、`ink` 等，**没有链接卡片**。
- **批注与分享。** 用户加的东西（墨迹、形状、批注）是独立的实体；被批注指着的块删掉以后，锚点变成 `target_deleted`（`core/src/anchor.rs:69`）。分享有工作区级和路径级的授权（`acl-edit`）、`ws.issue_share`、`ws.publish`。Agent 建的工作区归主人（README 1561）。

### 2.3 找材料

- **没有 `search` 命令。**
  - AICC 支持模型自带的网页搜索（`web_search`：`aicc_client.rs:1396`；Claude、Gemini 的映射在 `aicc/src/protocol/claude_messages.rs:892`、`provider/builtin/gemini.rs:627`），但 xllm 只能**关闭**它（`agent_tool/src/xllm.rs:1997`）。
  - Agent 浏览器（`agent-browser open|snapshot|run`）可以开无头浏览器去搜索引擎。
- **单篇材料入库。** `putSupplement`（`lib/site/pipeline.ts:359`）把一篇 `RawArticle` 翻译、封装成文章和 FeedObject。Spider 单删掉了 `site supplement put`，这段代码留给本单的 `site capture`。
- **已有材料。** Spider 库有全文（`site` 命令）；HomeStation 有 Inbox、Thread、关联和事件（Spider 单）。阅读习惯有三处：花园的 `reading.json`、Agent 浏览器的 `site visits`、HomeStation 的打开记录（`admission_history.opened_at`）。

## 3. 设计

### 3.1 全貌

```text
HomeStation Thread（一句话 + 规则）──「持续跟进」──► thread.follow = {mode, template, kind, schedule, …}
                                                             │
HomeStation Goal（主 Agent）的作业 topic-scan（每 15 分钟，不推理）◄── threads.list / reading.list ──┘
   │ metrics：每个 Topic 的新条目数、上次更新、下一个出刊时刻、画布上的新批注数
   ▼
检查脚本 topics 部分：到点了 / 有进展了 / 用户写了新批注 → run: true（理由写明 Topic 和原因）
   ▼
Activation（职责 topics，goal skill topic_desk），对每个到期的 Topic：
   判断现状 ─► 找材料：已有 FeedObject │ 触发 Spider 维护 Goal 的 src-* │ 写来源包交给 Spider 维护 Goal 安装 │ 搜索（模型自带 → 无头浏览器）
            │          └─► 搜到的：site capture --tags topic:<id> → capture.put → Inbox
            ─► 总结 / 过滤（没看过的优先、阅读习惯、上期批注、Topic 偏好）
            ─► buckyos aiws：用模板在 Topic 的文件夹里建画布 / 写块 / 改块
            ─► 记录 topics/<id>/log.jsonl，至多一条通知（带画布链接）
```

### 3.2 Topic 与 Goal（Q1、Q2、R1）

**Topic 记在 HomeStation 的 Thread 上**，交给 Agent 的设置写在 `thread.follow` 里：

```json
{ "mode": "issue|living", "template": "morning|season", "kind": "reading|work|private",
  "schedule": { "cron": "0 7 * * *", "timezone": "America/Los_Angeles" },
  "prefs": "<用户补充的一句话，可空>", "paper": { "workspace_id": null, "folder": null }, "since": 1764000000000 }
```

- `living` 模式没有 `schedule`。`kind` 由模板决定，用户不用选。`paper` 由 Goal 第一次出版时写回（`threads.set_follow`）。
- 用户在 Thread 页改设置或停止跟进时，HomeStation 直接改这个字段。Goal 下一次扫描就能看到，不用给 Agent 发消息。

**照看 Topic 的是 HomeStation Goal**：

- 本单给它加职责 `topics`：goal skill `topic_desk`、检查脚本里的 `topics` 部分、作业 `topic-scan`。
- Spider 单 OG3 的播种直接带上它们，只有交给 Agent 的 Thread 不为空时，这项职责才有事可做。
- 复杂的 Topic 自己一个 Goal 是以后的事（§9）。

**和来源打交道**（来源归 Spider 维护 Goal）：

- **让来源立刻同步**：`agent-session goal job run src-<source> --goal <Spider 维护 Goal> --wait`。同一个 Agent 的 Goal 可以触发别的 Goal 的作业（Spider 单 OG2）；不在同一个 Agent 时，等来源按自己的时间表同步。
- **加长期来源**：见 §3.3 第 2 步。

**规则。**

- 第一次照看一个 Topic 时，Goal 给它的 Thread 加一条规则 `{ list: "th-<id>", when: { tags_any: ["topic:<id>"] } }`（Spider 单的 `rules.put`），以后自己找到的材料打上这个标签，就进 Thread。
- Goal 也可以按用户的反馈改写这个 Thread 的规则：Thread 上被移除的条目、批注里说“这类不要”。改之前先 `rules.test`。

### 3.3 一次更新

对每个到期的 Topic，按顺序：

1. **判断现状。**
   - 读 `topics/<id>/TOPIC.md`（原句、用户说过的偏好和要求）、`log.jsonl` 的最后几条，以及 `topic-scan` 的 metrics。
   - 每次一张：这一期的时刻到了，但材料不够（没有没看过的新条目，搜索也补不出两条以上值得读的），就跳过这一期。`log.jsonl` 记 `skipped` 和原因，不建画布，不通知。
   - 一直用一张：新条目里没有真正的新进展（只是重复报道），就不更新。
2. **找材料**（三路，按成本从低到高，够了就停）：
   1. **已有 FeedObject**：
      - `reading.list {list: "th-<id>"}` 看这个 Thread 的条目和是否打开过；
      - `inbox.search` 查还没进任何列表的候选；
      - HomeStation 的关联和事件，看同一件事还有哪些报道；
      - 需要全文时，从 Spider 库读文章（`site` 命令）。
      - 先用没看过的；解释来龙去脉时可以引用读过的。
   2. **扩展源、要求源更新**（Q9）：
      - 某个来源上次同步早于一个周期的一半，就触发它（§3.2）。
      - 发现值得长期跟的来源（比如一直跟这支球队的记者）时，**Goal 自己做好来源包**：做法同 Spider 单的“Work 加来源”（复制样板、写 `extract.ts`、`site try` 核对）。然后 `site source put --state active`（记 `added_by: goal:<自己>`、`note` 写为哪个 Topic 加的）。
      - Spider 维护 Goal 的检查看到“有包没装”，安装、跑第一次同步，成功后通知用户：加了什么、为哪个 Topic、在哪里删（Spider 单 §3.9）。用户不满意，在 Agent 浏览器的来源列表里删掉即可。
      - 还没有 Spider 维护 Goal 时（用户从没接过来源），不能装：改为给用户发一条建议，带“加成阅读来源”的入口（Agent 浏览器的固定消息），由用户的 Work 接入。
      - 每周至多加一个；用户删掉的来源，Goal 不再加回来。常量写在 skill 里。
   3. **一次性搜索**（Q5）：Agent 尽力搜。
      - 当前模型支持网页搜索时，用 xllm 的网页搜索（FD2）；不支持或搜不到时，用无头浏览器打开搜索引擎的结果页（`agent-browser`），再打开结果读。
      - 找到的网页用 `site capture <url> --tags topic:<id>` 收进来：取页面、提取正文、翻译、封装成 FeedObject，`capture.put` 送进 Inbox（Q10 的那条输出）。
      - 上限：每次更新至多 3 次搜索、收 3 篇，常量写在 skill 里。
      - 只收公开页面，不绕付费墙和登录墙，规则同来源手册。
3. **总结 / 过滤。**
   - 输入：材料、Topic 偏好、用户习惯（HomeStation 打开记录、花园 `reading.json` 的画像、最近两期画布上用户写的批注：`aiws notes`）。用户在批注里问的问题，这一期有答案就回应，没有就写“还没有新消息”。
   - 输出：一份写给自己的工作稿 `topics/<id>/issues/<key>.md`：这一期选了哪些对象（`object_id`）、为什么、导语、分析。纪要说“Agent 写的分析可以作为工作文档保存”，就是这一份。
4. **更新画布**：用 `buckyos aiws`（§3.4、§3.5）。
5. **记录与通知。**
   - 在 `log.jsonl` 追加 `{key, at, mode, canvas, objects:[…], searches, captured, sources_added, skipped?}`。
   - 每次一张：每期一条通知（`agent-session notify send --key "paper:<thread>:<key>" --url <画布链接>`）。
   - 一直用一张：只在 Goal 判断是重要进展时通知，一天至多一条。

### 3.4 画报放在哪里（Q3、Q7）

- **按种类分工作区**：阅读画报、工作画报、私人画报各一个。每个工作区用 `aiws ws-ensure` 按名字找到或新建（名字如 `paper-reading`），归主人。早报和赛季画报都是阅读画报，模板包写明每个模板属于哪种。
- **一个 Topic 在工作区里占一个文件夹** `/surfaces/<Topic 短名>/`，路径写回 `follow.paper.folder`。
- **每次一张。**
  - 每期一张画布，放在 `/surfaces/<Topic>/<yyyy-mm>/` 下。用 `aiws template create <pkg>#morning --workspace <ws> --parent <文件夹> --seed <Topic>-<yyyymmdd>-<slot> --param …` 从模板建出来，然后填块。文件夹树就是目录。
  - 期里的内容是**当时的拷贝**：标题、摘要、要点、配图，外加每条的 `object_id` 和原文网址。原报道以后改稿是新对象，旧的一期不受影响。
- **一直用一张。** 第一次用 `season` 模板建一张画布 `/surfaces/<Topic>/<Topic>`。以后在上面加新的更新段，开头一块“最新进展”原地改写。
- **画布上的东西 Agent 都可以改，不设限制**（Q7）：
  - 它可以调整之前的段落、合并、挪位置，也可以改用户或朋友加的内容；
  - 改了别人写的内容，要在报告里说一句；
  - 删掉被批注指着的块，会让批注失去锚点，skill 里提醒先把批注的意思吸收进新内容。
- **分享按 Topic 的文件夹授权**（`aiws acl-edit set @grp /surfaces/<Topic>/ --allow read,comment,update`），同一个工作区里的不同 Topic 可以分别分享。
- **幂等。**
  - 每期的 `--seed` 由 Topic、日期、时刻确定，建出来的 id 也确定。重做时，“按模板建画布”发现这棵子树已经在了，就返回它，不会多出一张，然后改它的块。
  - 一直用一张时，每次更新有一个 `key` 写进 `log.jsonl`，重试时已经有的 `key` 不再追加。

### 3.5 用模板建画布与 `buckyos aiws` 的新子命令（Q4、R2、R3）

**AIWS 新增“按模板在已有工作区里建”**（R3：“aiws 应支持用模版创建画布”）：

- 新方法 `ext.add_from_template { workspace_id, pkg_id, template_id, parent_id, id_seed, title?, params? }`，返回建出来的根实体 id。
- 做法是把模板快照里的画布子树（连同它的内容文件夹、引用的对象和控件定义）载入到 `parent_id` 下面：
  - id 按 `tree.clone` 同样的规则由 `id_seed` 重映射；
  - 对象闭包写进这个工作区；
  - `{{params.<k>}}` 和 `reset.tables` 的处理同 `ext.create_from_template`；
  - 模板需要的控件，工作区里还没有的，一起带进来（同 `ext-import` 的依赖规则）；
  - 一次 Commit 完成。
- **同一个 `id_seed` 再来一次**：根 id 已经存在时，直接返回它、不写任何东西。
- 权限：调用方要能写这个工作区的 `parent_id`。
- README 里“never merged into an existing one (out of this phase)”那句改掉，写明两种用法。

**`buckyos aiws` 补的子命令**（R2），一一对应已有的 RPC，名字以实施时和现有子命令的风格为准：

| 子命令（建议） | 对应 RPC | 用途 |
| --- | --- | --- |
| `aiws template create <pkg>#<id> --workspace <ws> --parent <路径> [--seed ..] [--param k=v]` | `ext.add_from_template`（新） | 在已有的工作区里按模板建画布。不给 `--workspace` 时仍是现在的“新建一个工作区” |
| `aiws ws-ensure <name> --title ..` | `ws.ensure` | 按名字找到或新建一个工作区 |
| `aiws new <父路径> --folder --title .. [--id ..]` | `entity.create`（`container`） | 建文件夹 |
| `aiws add <画布路径> --richtext <md 文件> \| --asset <ObjId> [--id ..] [--after <id> \| --at x,y]` | `entity.create`（`cell`）、`asset.import_object` | 加一个块。图片直接引用 Spider 库里的 `cyfile`，不重传 |
| `aiws notes <路径> [--since <ms>]` | `doc.list_annotations` | 列出批注、便签，带锚定的块和时间 |

- 改块用已有的 `text replace`、`set-prop`、`mv`、`rename`、`rm`，读用 `cat`、`read`、`stat`。
- 每个子命令要有 `--help`、示例和 websdk 的测试；手册同步改，按 AGENTS.md 的 AIWS 一行。

**画报模板包 `paper`**（R3）：

- 源码放在仓库里，如 `src/tools/buckyos-agent/aiws-packages/paper/`：在一个工作区里把 `morning`、`season` 两张版式画布做好，用 `aiws template export` 导出成包的源，提交进仓库。
- 构建时打成 `.pikg`，随 `buckyos-agent` 分发（`finish_agent_tools_copy.py`、`build_aios`）。
- **HomeStation Goal 第一次出版前**，检查主人的库里有没有这个包、版本对不对（`aiws library list`），没有就 `aiws library install <分发目录里的 paper.pikg>`。版本落后就重装。
- 每个模板声明：
  - 种类（`reading`）；
  - 画布模式；
  - 参数（Topic 名、日期、期号）；
  - 版式里各块的角色：标题、日期、导语、段标题、条目、分析、配图。用块的 id 约定，如 `hd`、`lead`、`s1-title`、`s1-i1`。Agent 照角色填内容。
- `topic_desk` 的 `references/templates/<template>.md` 写明每个角色该填什么、一期几段、每段几条。
- `free` 还是 `flow` 由 S0-2 在手机宽度下比较后定，写进模板。我倾向 `flow`：手机上读起来顺，Agent 不用算坐标。前提是 `flow` 页上能画墨迹、能批注。
- 填块要调十几次 `aiws`。Goal 可以把常用的一串写成自己工作区里的脚本反复用（“早期运行为重复交付准备工具”），脚本里也只调 `aiws`。

### 3.6 首批模板与入口（Q6、Q8）

| 模板 | 种类 | 模式 | 参数（来自 Thread 和 `follow`） |
| --- | --- | --- | --- |
| `morning` 阅读早报 / 晚报 | 阅读画报 | 每次一张 | 出刊时间（cron + 时区）、偏好一句话。一期 3–4 段、每段 2–5 条 |
| `season` 赛季 / 事件画报 | 阅读画报 | 一直用一张 | 偏好一句话。开头“最新进展”，下面按时间排的更新段 |

入口：

- **HomeStation 的 Thread 页**：页头加“持续跟进”，打开一张单页：
  - 选模板，就是选模式：“每天几点出一期”，或“有进展就更新同一张”；
  - 写一句补充偏好。
  - 保存就写 `thread.follow`。之后 Thread 页显示“最新一期 / 上次更新”和链接，“停止跟进”清掉 `follow`（已有的画报保留）。
  - 用户还没有 Agent 时，这个按钮说明要先有 Agent。
- **在对话里说**：比如“每天早上 7 点给我一份关于 X 的早报”。UI 会话用 HomeStation 的 `threads.draft` + `threads.create` 建 Thread，再 `threads.set_follow`。这几个方法在 Agent 白名单里（HS2），`ui_core` 里加一句做法。
- AI Workspace 新建对话框里的“画报”：不在本单。不过模板包装进库以后，用户在 AIWS 里也能看到这些模板。

### 3.7 检查与作业

- **作业 `topic-scan`**：每 15 分钟一次，不推理。
  - 程序放在 Jarvis 包的 `goal_jobs/topic_scan/`，做法同 Spider 单的 `goal_jobs/hs_scan/`，不加新命令。
  - 它列出交给 Agent 的 Thread，算出每个的新条目数、上次更新、下一个出刊时刻，以及画报文件夹里的新批注数（经 `aiws notes`），写进结果行的 `metrics`。
- **检查脚本的 `topics` 部分**（加进 `goal_checks/homestation.ts`）按 `metrics` 判断，满足任一条就 `run: true`，理由写 Topic 和原因：
  - 每次一张：这一期的时刻已过、`log.jsonl` 里没有这个 `key`，且离出刊时刻不到 2 小时。过了太久就记“错过”，不补出。
  - 一直用一张：新条目 ≥ 3，或 ≥ 1 且距上次更新满 24 小时。
  - 画报上有用户新写的批注（每个 Topic 一天至多因此醒一次）。
  - 常量写在脚本开头。和 `scan` 部分合并：同时有几项时，按 `self_improve` 的做法只给一项理由，其余留到下一次。
- **预算。** 一期早报花多少 token 由 S0-1 实测。HomeStation Goal 的周期预算由 `scan`、`topics` 两项共用，不够时 `goal_upkeep` 照常处理（降频、少搜），不加机制。

### 3.8 手册

- **goal skill `topic_desk`**（新）：
  - 正文就是图里那条线（§3.3），讲材料怎么选、要点和“为什么选它”怎么写、什么时候跳过；
  - 搜索的两级做法和上限、自己加来源的做法和上限；
  - 画布可以改什么、改了别人的内容要说明；
  - 通知规则；
  - `references/templates/morning.md`、`season.md`（各角色填什么）；
  - 一份完整的“出一期”的 `aiws` 命令样例；
  - 结尾放一张“提交前再看一遍”的清单（Goal 改进单的经验：弱模型对 skill 中段的格式要求执行差）。
- `spider_ops`（Spider 单）：装好别的 Goal 放进来的来源包后通知用户的格式。
- `goal_delivery`：AIWS 交付物不再要求先开 Work 建，指向“用模板建画布”和 `aiws` 的新子命令。
- `aiworkspace_template_dev`：模板的两种用法（新工作区、已有工作区里的画布）、新子命令。
- `ui_core`：“想持续看某件事 / 要一份报”的做法（§3.6 对话入口）。
- AGENTS.md：
  - AIWS 一行加 `ext.add_from_template`、新子命令、画报模板包；
  - Goal 一行的 HomeStation Goal 加 `topics`、`topic_desk`、`goal_jobs/topic_scan/`；
  - `buckyos-agent` 一行（或个人重排站那一行）加 `aiws-packages/paper/` 的打包。

## 4. 任务

### 4.0 S0：试做与契约（先做）

- [x] S0-1 **手工出一期。** 在本机 Zone 上用一个真实的 Thread（Spider 单 V1 的那个），在 Work 里按 §3.3 手工走一遍（`aiws` 缺的部分先用 websdk 的 Deno 脚本代替），记录：
  - token、耗时、搜索次数；
  - 哪一步最贵；
  - 用了哪些已有对象。
  据此定 §3.3、§3.7 的常量，写进 §11。
- [x] S0-2 **AIWS 实测**（手机宽度，Chromium）：
  - `flow` 和 `free` 两种画布上读、画墨迹、批注各一次；
  - `asset.import_object` 引用 reflow 桶里图片的 `cyfile`（和 Spider 单 S0-1 一起验）；
  - 按路径授权后，朋友只能看到那个 Topic 的文件夹；
  - 删掉一个被批注指着的块，看批注怎么显示。
  结论写进模板。
- [x] S0-3 **契约**：
  - AIWS README 和方法表加 `ext.add_from_template`；
  - `buckyos aiws` 新子命令的参数和输出（写进 websdk 的 aiws 文档）；
  - HomeStation 协议文档加 `thread.follow`、`threads.set_follow`、`inbox.search` 和白名单的变化；
  - Agent State Protocol 的 HomeStation Goal 一节加 `topics`。

### 4.1 AW：AIWS 与 `buckyos aiws`

- [x] AW1 AIWS 服务端 `ext.add_from_template`（§3.5）：载入子树、按种子重映射 id、对象闭包、参数替换、`reset.tables`、缺的控件一起带进来、同一种子幂等、权限。`server/tests/` 加用例（含重复调用、参数替换、跨控件依赖、没有写权限）。
- [x] AW2 websdk：`aiws_write` / 客户端加对应方法；`aiws template create --workspace --parent --seed`、`ws-ensure`、`new`、`add`、`notes`（§3.5）。参数、输出、错误码、`--help` 与示例风格同现有子命令；测试。
- [x] AW3 本机 Zone 上真实跑一遍：建工作区、文件夹，按模板建画布（两次同一种子只有一张），加 richtext 和图片块，列批注。websdk 先推，再更新 buckyos 里的 CLI 分发包。
- [x] AW4 画报模板包 `paper`：`morning`、`season` 两个模板（版式、种类、参数、块的角色 id），源码进仓库，构建时打成 `.pikg` 随 `buckyos-agent` 分发；在 Desktop 里打开两种画布，手机宽度截图对照。

### 4.2 FD：找材料

- [x] FD1 `site capture <url|file> [--tags a,b] [--no-translate]`（`site` 的子命令，不是新命令）：
  - 普通请求取页面，用 `ctx.blocks` 加一段通用的正文定位（取文字最多的那块）提取；取不到就返回 `program`，让 Agent 改用浏览器取了再给 `--file`；
  - 存成 `_found` 来源下的文章，含 FeedObject，`--tags` 写进 FeedObject 的 `tags`；
  - `capture.put` 送进 Inbox；
  - 复用 `putSupplement` 的翻译、封装那一段。
- [x] FD2 搜索（Q5）：
  - `agent_tool/src/xllm.rs` 加一个开启 `web_search` 的选项。按 AICC“不自动换模型”的原则，模型不支持时直接报错、不换模型，Agent 转用浏览器。xllm 手册写明哪些模型支持。
  - `topic_desk` 写明无头浏览器的做法：开哪个搜索引擎的结果页、怎么读结果、被拦时怎么办。
- [x] FD3 自己加长期来源（Q9）：
  - `site source put` 记 `added_by`；
  - `topic_desk` 写明条件、每周上限、没有 Spider 维护 Goal 时改发建议；
  - Agent 浏览器来源列表里由 Goal 加的来源标“Agent 为 <Topic> 加的”。
  - 安装和通知在 Spider 单 OG5、OG6。

### 4.3 HS：HomeStation 一侧

- [x] HS1 Thread 页的“持续跟进”单页、`follow` 的显示（最新一期、上次更新、链接）、停止跟进；没有 Agent 时的说明；Mock 和 8 种语言的文案。
- [x] HS2 kRPC `threads.set_follow`、`inbox.search {query, since, limit}`；Agent 白名单加 `threads.draft`、`threads.create`、`threads.set_follow`、`inbox.search`（前两个的实现在 Spider 单 SR4，这里只放开给 Agent）。

### 4.4 TG：HomeStation Goal 的 `topics` 职责

- [x] TG1 goal skill `topic_desk`（§3.8），连同两份模板说明、完整的命令样例和收尾清单。
- [x] TG2 `goal_jobs/topic_scan/` 程序和测试；`goal_checks/homestation.ts` 的 `topics` 部分，`deno check` 并用手写的 `ctx` 走一遍各分支。
- [x] TG3 Spider 单 OG3 的播种带上 `topics`（职责、skill、作业），策略版本加一。
- [x] TG4 真实模型回放：在 `lib_opendan/tests/goal_replay.rs` 加两个样例：
  - 到点出一期，有材料；
  - 到点但没有新东西，应该跳过。
  跑法见 [Goal 改进单](opendan-goal-session-improve-todo.md) §11。注意给 shell 加桩（`tests/common/replay.rs` 已经有 crontab、sudo 等的桩），别让样例在本机真实环境里装定时任务。

### 4.5 MN：手册

- [x] MN1 `topic_desk`、`goal_delivery`、`aiworkspace_template_dev`、`ui_core` 按 §3.8 改。
- [x] MN2 AGENTS.md 三行。

## 5. 顺序与并行

1. S0-2、S0-3 和 AW 组现在就能做，不依赖 Spider 单。AW3、AW4 要本机 Zone。
2. S0-1 要一个真实的 Thread，等 Spider 单的 HI、SR 至少能跑通 V1。
3. HS 组在 Spider 单 SR4 之后做（`threads.*`、`rules.*` 和白名单在那里）。
4. FD1 依赖 Spider 单的 SL 组和 HI2；FD2 独立；FD3 的安装那一半在 Spider 单 OG5、OG6。
5. TG 最后做，需要 AW、HS、FD1，以及 Spider 单的 OG2、OG3。

## 6. 验收

取自纪要 §5。先用可控的来源样本重放，再用真实来源。

| 编号 | 场景 | 可观察结果 |
| --- | --- | --- |
| V1 | 两份画报、一个事件（纪要原场景） | 早报第一期上写一条批注；第二期出版后，从目录重开第一期，内容和批注都还在，原报道改稿也不影响它。赛季画报上人工加一段文字和一个圈画，再触发一次更新和一次重试：事件画布接着往下写，同一期、同一次更新都没有重复；人工内容如果被 Agent 改了，报告里有说明 |
| V2 | 新发现无需先订阅 | 给 Topic 一个库存材料回答不了的问题（写在批注里）。Goal 搜到一次性来源（模型搜索，或者关掉它后用无头浏览器），在下一期里回答并引用；这篇进了 Inbox，并按标签出现在 Thread 里 |
| V3 | Goal 自己加来源 | Goal 发现一个值得长期跟的来源，放进来源包；Spider 维护 Goal 装好、同步成功后，用户收到一条通知；来源列表里能看到它、标明是为哪个 Topic 加的；用户删掉后，Goal 不再加回来。没有 Spider 维护 Goal 时，用户收到的是一条建议，点了以后由 Work 接入 |
| V4 | 持续找新 | 来源新增一篇匹配的文章：Thread 里先出现，到下一个出刊时刻进了早报。Goal 重启后照常出下一期，不补发、不重复 |
| V5 | 不值得出刊 | 到点时没有新材料：不建画布、不通知，`log.jsonl` 和 Goal 报告里写明原因 |
| V6 | 成本 | 两次出刊之间只有检查脚本和作业在跑，不推理。从运行记录抽查：每期多少 token、几次搜索、哪些步骤调了模型 |
| V7 | 共同维护与分享 | 一个 Topic 的文件夹邀请一位朋友：每一期朋友都能打开，看不到同一工作区里别的 Topic；朋友加的内容在下一次更新后还在，或者在报告里说明了改动 |
| V8 | 模板 | 主人的库里没有 `paper` 包时，Goal 第一次出版前装上；两个 Topic 的早报在同一个阅读画报工作区里各占一个文件夹；用户在 AIWS 里也能看到这两个模板 |

## 7. 验证命令与 DV 注意

- AIWS：`cargo test -p aiworkspace -p aiworkspace-core -- --test-threads=1`（在 `src/` 下），含 `ext.add_from_template` 的用例。Desktop 打开画布做 V1 的截图对照，手机宽度。
- websdk：`aiws` 新子命令的测试（按 websdk 的测试入口）；buckyos 里更新 CLI 分发包后，`buckyos aiws <子命令> --help` 能看到。
- `src/tools/buckyos-agent` 下：`deno test -A lib/ commands/`（含 `site capture`）；`deno check` 检查脚本和 `goal_jobs/topic_scan/`；`paper` 包的打包能过。
- `cargo test -p libopendan --lib skills`、`--test goal_session --test goal_jobs`。改了内置 behavior，要确认 `behaviors/*.toml` 都能解析。真实模型回放：`cargo test -p libopendan --test goal_replay -- --ignored --nocapture --test-threads=1 <case>`。
- HomeStation：`cargo test -p homestation`、Desktop `homestation*.spec.ts`。
- 真实 Zone：本机 Zone 或 PVE 上的 ssotest 环境。
  - 改了 AIWS 服务要重新构建部署；改了 `buckyos-agent` 要重建 aios 镜像；改了 Jarvis 包（手册、`goal_checks/`、`goal_jobs/`）要重新打包；websdk 的 CLI 要先推。
  - V1 的“改稿”用本机来源替身（`test/agent_browser_dv/`）制造。

## 8. 已知风险

- HomeStation Goal 的 `scan` 和 `topics` 共用 24 小时 200 万 token 的预算。Topic 多了会挤掉扫描，需要时把复杂的 Topic 拆出去（§9）。
- 模型自带的网页搜索不是每个 Provider 都有；无头浏览器搜索可能被搜索引擎拦（验证码、频率限制）。两条都不通时只剩已有材料和来源同步，`topic_desk` 要写明这时怎么报告。
- Goal 自己加来源，会长期花翻译 token。靠每周上限和通知让用户知道，用户删了就不再加回来。来源包的质量没有 Work 那样的人在场核对，靠 `site try` 的核对和 Spider 维护 Goal 的第一次同步把关。
- 用户正在编辑画布时 Agent 提交会冲突：重读再改，三次不成留到下一次，不覆盖。
- Agent 可以改画布上的一切（Q7），会让用户或朋友写的内容被改掉、批注失去锚点。靠 skill 里的提醒和报告里的说明，不设硬限制。
- 一期画布里有原文的摘要和配图，分享给朋友时这些也一起给了。登录来源的材料默认不进画报（`topic_desk` 写明），其余按方向文档“可以分享给朋友”处理。
- 模板包随 `buckyos-agent` 分发、由 Goal 装进主人的库。用户改了库里的模板或删了包，Goal 下次会按版本重装，用户的改动会被覆盖。以后如果允许用户改模板，再定版本规则。

## 9. 不在本单

- 复杂的 Topic 有自己的 Goal（Q1 的“原则上”那一半）：拆分的判断和做法以后做。
- 工作画报（要读邮件、日程，方向 §三）、私人画报、学习日报和“每日一测”。工作区的种类已经留了位置。
- AI Workspace 新建对话框里专门的“画报”入口（Q8）。
- 把一期画报发到 HomeStation 动态（HomeStation 已经能发 AIWS 工作区，以后接上即可）。
- 一个 Topic 交给多个 Agent。

## 10. owner 裁决

### 10.1 第一轮（2026-11-29）

| 编号 | 问题（我的推荐） | owner 答复 | 落实 |
| --- | --- | --- | --- |
| Q1 | Topic 和 Goal 怎么对应？（每个 Agent 一个阅读 Goal，兼管来源和所有 Topic） | 原则上，复杂的topic有一个自己独立的goal , 简单的topic共用一个goal. 先做共用的模式吧 | 只做共用，共用的是 HomeStation 内置 Goal（见 R1）。复杂 Topic 单独的 Goal 放进 §9 |
| Q2 | Topic 记在哪里？（HomeStation 的 Thread 上，`thread.follow`） | 按推荐 | 按推荐（§3.2） |
| Q3 | 画报放在哪里？（一个 Topic 一个 AIWS 工作区） | 这个看画报模版。但可以把私人画报，工作画报，传统报纸画报（阅读画报）都独立工作区 | 工作区按种类分（阅读、工作、私人），模板写明自己属于哪种；一个 Topic 在其中占一个文件夹，按文件夹分享（§3.4） |
| Q4 | 写画布用什么？（新增共用命令 `paper`） | 不要增加命令，用aiws的相关命令 | 去掉 `paper` 命令，缺的补成 `aiws` 的子命令（见 R2）；`paper scan` 改成 Jarvis 包里的作业程序 |
| Q5 | 一次性搜索怎么做？（给 xllm 开 `web_search`） | agent尽力搜索，保底就是用无头浏览器 | 先用模型自带的网页搜索（要给 xllm 加开启的选项），不支持或搜不到时用无头浏览器开搜索引擎（§3.3、FD2） |
| Q6 | 首批模板？（早报 + 赛季 / 事件画报） | 按你的推荐 | 按推荐（§3.6） |
| Q7 | 一直用一张时 Agent 能动哪些？（只动自己的块） | 都可以修改，不限制 | 不设限制；改了别人的内容在报告里说明，删被批注指着的块前先吸收批注的意思（§3.4） |
| Q8 | 入口？（Thread 页和对话） | 按建议 | 按推荐（§3.6） |
| Q9 | Goal 发现值得长期跟的来源时，能自己加吗？（不能，提升级请求） | 能。不过会给用户一个通知，用户不满意可以删除 | Goal 自己做好来源包，Spider 维护 Goal 安装并通知用户；每周至多一个，用户删了不再加回（§3.3、FD3、V3） |
| Q10 | 图里“总结/过滤”左边那条没标注的输入是什么？（上一期画报和批注） | 那个是输出，扩展搜索找到的FeedObject可以进标准的feedobject inbox | 那条是输出：搜到的材料经 `site capture` 进 Inbox，Goal 打 `topic:<id>` 标签、Thread 的规则收进来（§1.1 的图、§3.3）。上期批注仍作为“用户习惯”的一部分。事件画报的通知没有另答，按推荐 |

### 10.2 第二轮：对我推论的答复（2026-11-29）

| 编号 | 我的推论 | owner 答复 | 落实 |
| --- | --- | --- | --- |
| R1 | 共用的 Goal 是 HomeStation 内置 Goal，和来源维护、扫描同一个 | Spider来源维护是独立的Goal，剩下的是HomeStation内置。（另：这个就是用户的主Agent的GoalSession） | Topic 和扫描归 HomeStation 内置 Goal（主 Agent 里），来源归独立的 Spider 维护 Goal。要“让来源同步”就触发它的作业（同一个 Agent 的 Goal 可以触发，Spider 单 OG2）；要“自己加来源”，就把来源包交给它安装（§3.2、§3.3）。这两条是再推一步的做法 |
| R2 | 给 `buckyos aiws` 补通用子命令 | 补充aiws命令 | 补 `ws-ensure`、`new`、`add`、`notes`，`template create` 加 `--workspace --parent --seed`（§3.5、AW2）。原来提的 `clone` 不再需要，用模板建画布代替 |
| R3 | 画报模板写成 `topic_desk` 里的文本说明 | 我觉得还是模版包好一点，aiws应支持用模版创建画布 | 画报模板是 AIWS 模板包 `paper`；AIWS 新增 `ext.add_from_template`，在已有工作区里按模板建画布；包随 `buckyos-agent` 分发，Goal 第一次出版前装进主人的库（§3.5、AW1、AW4） |

## 11. 实施记录

2026-11-30 实施，基线 `b637d2a75`（Spider 单已提交为 `048f00bbb`）。**未提交。** 两个仓库都有改动：buckyos 和 buckyos-websdk（`cli/modules/aiws.ts`、`src/aiws_*.ts`、`src/aiworkspace_client.ts`、`src/xllm/*`、`dist/`）。websdk 要先推，buckyos 里的 CLI 分发包才能用上新子命令。

### 11.1 逐条记录

| 任务 | 改了什么 | 验证 |
| --- | --- | --- |
| S0-1 | 没有在 Work 里手工走一遍，改用真实 Zone 上 Goal 自己出的第一期量（11.5 V1：一期约 19 万 token、158 s、0 次搜索；没有逐步拆分哪一步最贵）和两个真实模型回放（20 万 / 12 万）。常量沿用画报单的值，写在 `topic_desk` 的 Constants：`ENOUGH` 2、每次至多 3 次搜索收 3 篇、每周至多加一个来源；检查脚本：出刊窗口 2 小时、一直用一张 3 条或 1 条且满 24 小时、批注每 Topic 每天至多醒一次 | 11.4、11.5 |
| S0-2 | 本机 Zone、Chromium 390×844 实测 flow / free，见 11.3 的结论。测试工作区 `ws_2611tv1p`（版式）、`ws_26119lsg`（按路径授权）保留 | 截图和用例在当天会话的 scratchpad，结论写进了模板（AW4）和 `topic_desk` |
| S0-3 | AIWS README（`ext.add_from_template`、模板 `meta`、Agent 的库）、`doc/workspace/kernel/12-接口治理与验收.md`、`doc/workspace/hello-controls/README.md`；HomeStation 协议文档（`thread.follow`、`threads.set_follow`、`inbox.search`、`reading.list since`、`reading.opened`、白名单）、Durable Data Schema 的 settings 一行；Personal Site Protocol §5.7（`site capture`、`_found`、`added_for`）；Agent State Protocol §9.7（HomeStation Goal 的 `topics`）、§9.9（Goal 会话也有 `OPENDAN_GOAL_ID`）；`doc/llm_context/local_llm_context_protocol.md` 与 `product/xllm/PRD.md`（`--web-search`） | 文档 |
| AW1 | `ext.add_from_template`：`store/src/template.rs` `Workspace::template_add`（快照转 `entity.create` 等 op、按 `clone_id(id_seed, old)` 重映射、按调用方权限判、一次提交），`server/src/ext.rs`、`methods.rs`；模板条目 `meta`（≤4 KiB，`schemas/template.schema.json`、导出、校验、`ext.list_library`）。返回 `root_id`、`roots`、`ids`、`created`；同一种子再调不写；那张画布已删时多 `deleted: true` | `server/tests/ext.rs` `templates_added_into_existing_workspaces` |
| AW1+ | Agent 的模板库就是主人的库（所有库操作用 `caller.owner_principal()`，`ext.list_library` 多 `owner`；只读 Agent 不能装卸）；`own_binding` 认主人的桶，CLI `library install` 上传到 `user/aiworkspace/<owner>/exports` | `an_agents_library_is_its_owners` |
| AW2 | websdk：`aiws ws-ensure`、`new`（`--folder` / `--canvas [--layout]`）、`add`（`--richtext` / `--text` / `--asset`，`--after` / `--at`，`--title` 同时给数据起名）、`notes`（`--since`）、`rm`（块 / 画布连内容文件夹 / 画布文件夹）、`template create --workspace --parent --seed`（输出 `ids`、`path`、`url`）；`text append|replace|rm` 接受块 id，`text replace --all`；`acl-edit set|rm` 对画布和画布文件夹连带内容文件夹（返回 `linked`）；`aiws_ext.ts` 认模板 `meta`。顺手修了 `acl-edit publish|unpublish <路径>` 读错 `doc.resolve` 字段的既有缺陷 | `cli/tests` 193 条、jest `tests/aiws_*` 91 条；对独立起的 aiworkspace 后端实跑了每个子命令 |
| AW3 | 本机 Zone 见 11.4 | — |
| AW4 | 画报模板包 `paper.buckyos.bns.did` 0.1.0：源码 `src/tools/buckyos-agent/aiws-packages/paper/`（`make.ts` 起独立 aiworkspace 建画布并导出，输出确定），`finish_agent_tools_copy.py` 用标准库打成分发副本里的 `aiws-packages/paper-0.1.0.pikg`。`morning`（参数 `topic`、`date`、`edition`；块 `hd`、`lead`、`s1-title`…`s3-title`、`s1-i1`…`s3-i3`、`analysis`）、`season`（参数 `topic`；块 `hd`、`latest`、`u1-title`、`u1-i1`、`u1-i2`，新的更新在上）。`meta` 写 `kind`、`mode`、`roles`。说明在 `goal_skills/topic_desk/references/paper.md` | `tools/tests/test_finish_agent_tools_copy.py` 新增 3 例（tools 测试 152 全过）；`buckyos pikg info` valid；独立后端上装、升级、同种子两次只一张、填满一期、season 更新两次、手机 390 宽截图 |
| FD1 | `site capture <url> [--file] [--tags] [--no-translate]`（`lib/site/capture.ts`）：正文定位 `mainElement`（`extract.ts`）、付费墙和登录墙按 `auth` 拒收、取不到正文以 `program` 失败并提示用 `agent-browser` 取了再给 `--file`；保留来源 `_found`（索引 `_data/feed/_found.json` ≤100 条，清理同来源）；重复收同一网址：没变不写、新标签出新版本、原文变了重做；已属某来源的文章不动 | `deno test -A lib/ commands/` 169 条；5 张 fixture 网页 |
| FD2 | `agent_tool xllm --web-search`（`TaskOverrides.web_search`）：先 `route.resolve` 看路由到的模型能不能搜，不能就报 `unsupported_operation`，不让 AICC 换模型；提示词加一行要求写出所依据网页的完整网址。websdk 的 xllm TS 移植对等加了选项。手册 `cmd_skills/xllm` 加“Web search”一节 | `cargo test -p agent_tool` 375 条（`grep_tool` 3 条因本机没有 `rg` 失败）；websdk jest xllm 306 条 |
| FD3 | `site source put --for <Topic> --goal <goal_id>`：`added_for`（`note` 已是接入失败的原因，没有复用）；`site source list` / `site status` 带出；Desktop「Agent 浏览器」来源列表和详情标“Agent 为“X”加的” | `packages_test.ts`；agent-browser e2e 4 个 spec |
| HS1 | Thread 页 `thread/FollowSection.tsx`：持续跟进单页（每天几点出一期 / 有进展就更新同一张、补充偏好）、跟进中的显示（出刊方式、最新一期链接）、修改、停止跟进（确认、说明已有画报保留）、没有 Agent 时的说明；Mock 场景 `?scenario=followed`；`src/i18n/homestation-follow.ts` + 8 种语言 | `homestation.threads.spec.ts` 13/13（新 4 例）；真实 Zone 见 11.4 |
| HS2 | `Thread.follow` 有类型（校验：数字 5 段 cron、IANA 形状的时区、多余字段拒收）；`threads.set_follow`（整体替换 / `patch: {paper, last}`，停止后补丁报 `notFollowed`）；`inbox.search`；`reading.list` 加 `since`，`meta` 带 `admitted_at`、`opened_at`；新 `reading.opened`（Desktop 打开详情时记）；Agent 白名单加 `threads.draft`、`threads.create`、`threads.set_follow`、`inbox.search` | `cargo test -p homestation`（含带 `topic:` 标签的 `capture.put` 被 `tags_any` 规则收进 Thread） |
| TG1 | goal skill `topic_desk`（英文，含完整的出一期命令样例和收尾清单）+ `references/paper.md` | `--lib skills`、websdk skill lint |
| TG2 | 作业 `goal_jobs/topic_scan/`（每 15 分钟，不推理；`cron.ts` 按 IANA 时区算出刊时刻；`buckyos aiws notes` 数新评论；附 `material.ts`、`search.mjs`、`page.mjs` 给 Goal 用）；检查脚本 `topics` 部分（到期的一期、一直用一张的新进展、新评论；一次只给一个理由；没完成的再唤醒一次；迟了记错过、不补） | Deno 32 条 |
| TG3 | 播种：`HOMESTATION_JOBS` 加 `topic_scan`，skills 加 `topic_desk`，objective / 约束加 `topics`，`HOMESTATION_POLICY_VERSION` = 2。另修既有缺陷：Goal 会话的环境没有 `OPENDAN_GOAL_ID`（`spider_ops`、`inbox_scan` 里的 `$OPENDAN_GOAL_ID` 展开为空） | `--test goal_session` 59、`--test goal_jobs` 14 等 |
| TG4 | 回放 `a_topic_issue_comes_out_when_there_is_material`、`a_topic_issue_with_nothing_new_is_skipped`：HomeStation 桩 + `buckyos aiws` / `agent-browser` / `xllm --web-search` / `site capture` 桩，用包里真实的 `paper.md` | 见 11.4 |
| MN1 | `topic_desk`；`goal_delivery`（AIWS 交付物不再要求先开 Work）；`aiworkspace_template_dev`（`content.md`、`controls.md`、`sharing.md`）；`ui_core`（“持续看某件事 / 要一份报”）；`inbox_scan`（`topic:` 规则不收窄）；`opendan_agent_dev/references/authoring.md`；`reading_sources`、`browser/references/reading.md`（删 Goal 加的来源时告诉那个 Goal）；`spider_ops`（`added_for`）；`src/tools/buckyos-agent/readme.md` | 手册 lint |
| MN2 | AGENTS.md 的 AIWS、Spider/HomeStation、Goal 三行 | — |

### 11.2 替 owner 定的、待确认

| 编号 | 事项 | 怎么定的 |
| --- | --- | --- |
| J1 | 按 Topic 文件夹分享时，画布的内容在 `/data/canvas-content/<每期>`，不在文件夹下，朋友看得到画布、看不到内容（S0-2） | 沿用权限 PRD“画布授权写两行”：CLI `acl-edit` 对画布文件夹连带下面每期的内容文件夹；新出的一期由 Goal 再 set 一次（`topic_desk`）。没有改服务端的判定规则（S0-2 建议过“内容文件夹跟着画布的权限走”）。Desktop 的规则编辑器对文件夹还不连带 |
| J2 | flow 画布不能手写墨迹、不能贴便签 | 画报用 flow（S0-2：free 在手机上第一次打开缩到看不清，Agent 还要算坐标）；V1 的“圈画”第一期用选中文字评论代替。要手写得另开 AIWS 需求 |
| J3 | Agent 的模板库 | 就是主人的库（同 R16：Agent 没被单独配置时按主人判定）。只读 Agent 不能装卸；Agent 的 `ws.import` / 带桶的资产导入也改为用主人的 exports 桶 |
| J4 | “为哪个 Topic 加的” | 新字段 `added_for`（`--for`），不复用 `note`；`site source put --goal`（Goal 会话补了 `OPENDAN_GOAL_ID` 后可省） |
| J5 | `site capture` 收到的页面已经是某个来源的文章 | 不动它、不加 `topic:` 标签（改它的版本会和来源作业冲突）；Goal 用 `reading.list` / `inbox.search` 找 |
| J6 | 模型自带搜索 | xllm 先问 AICC 路由到哪个模型，不能搜就报错，不让 AICC 换模型；网址只靠提示词要求写在回答里（AICC 不回传引用） |
| J7 | `follow` 的校验 | cron 只收数字 5 段；时区只查形状；`last.url` 可选；修改设置时保留原时区 |
| J8 | “没看过”的依据 | 新方法 `reading.opened`，Desktop 打开详情时记；以前只有“关注补看”里打开才记 |
| J9 | Topic 的位置与 Goal 的工作文件 | Topic 在 AIWS 里的文件夹 id 就是 Thread id（`follow.paper.folder` 存 id）；`TOPIC.md`、`issues/`、`log.jsonl` 放在 `topic-scan` 作业的 `data/topics/`（Goal 会话的目录随 epoch 变），删这个作业会删掉它们 |
| J10 | 出刊时刻的精度 | 一次 Activation 一个 Topic；检查每 30 分钟一次，所以出刊最多晚 30 分钟；超过 2 小时记错过。预算没改（每次 30 万、24 小时 200 万） |
| J11 | 模板 | 文字和占位用英文（Agent 全部替换成主人的语言）；一条新闻是一段（加粗标题加换行），不是 H3 加几段：按角色段落替换时重跑不多出段落，段落上的评论也跟得住；season 新的更新在上 |
| J12 | CLI 细节 | `--param` 一个参数里逗号分隔（CLI 框架不支持重复选项）；`aiws rm` 不要求 `--yes` |

### 11.3 S0-2 结论（摘要）

- 画报一律 `flow`：手机上不横向滚动，正文 15px，图片铺满列宽；free 第一次打开缩到 0.16–0.27，每期都要先放大。
- flow 上读者能评论整块、选中文字评论；不能墨迹、便签（J2）。删块会连带删数据，评论变成“目标已删除”；改写时保留原句，区间评论能跟过去。
- `asset.import_object` 直接引用 Spider 的 `cyfile`：不拷贝字节，AIWS 这边的绑定不过期（Spider 那边 181 天）。Spider 的图里有 36×36、96×96 的图标和头像，只选宽 ≥400 的。
- 按文件夹分享见 J1；朋友界面上评论入口是灰的（只看工作区级能力），已修（`ui/annotationInfo.ts` `commentsIn`）。flow 页图片下约 78px 空白是悬停才显示的文件信息行一直占位，已在 `@media (hover: none)` 里隐藏。
- 朋友能看到工作日志：提交说明、块和数据的名字里不要出现别的 Topic（写进了 `topic_desk`）。

### 11.4 验证

（真实 Zone 的结果见 11.5。）

- AIWS：`cargo test -p aiworkspace -p aiworkspace-core -p aiworkspace-store -- --test-threads=1`：新用例全过。已知失败 2 条与本单无关：core `apply_log.rs` `recorded_deltas_replay_without_the_planner`（HEAD 就失败，要 `AIWS_REGEN=1` 重录）、store `session.rs` `a_registry_from_before_gets_the_speaking_columns`（旧 fixture）；`activity.rs` 2 条在高负载下启动超时，单独重跑通过。
- HomeStation：`cargo test -p homestation -- --test-threads=1` 全过。
- libopendan：`--lib skills` 14、`--lib maintenance` 4、`--test goal_session` 59、`--test goal_jobs` 14、`--test memory_maintenance` 13、`--test tool_session_token`、`--test xagent_cli skills_are` 全过。
- agent_tool：375 条过（`grep_tool` 3 条因本机没有 `rg`）。
- buckyos-agent：`deno test -A lib/ commands/` 169 条；Jarvis 包 Deno（检查脚本、`topic_scan`、`hs_scan`、`spider_ops`）32 条；`deno check`、`deno lint`。
- websdk：`cli/tests` 193、jest `tests/aiws_*` 91、`tests/xllm` 306；`tsc`；`pnpm run build`。`deno lint` 有一条基线失败（`cli/tests/aiws_run_exec_test.ts:190`）。
- Desktop：`tsc -p tsconfig.app.json`；`homestation.threads.spec.ts` 13/13、aiworkspace 相关 10 个 spec（含 `permissions.spec.ts` 新的朋友评论用例、`flow.spec.ts` 图片下无空白）、agent-browser 4 个 spec。基线就失败的：`datamode.spec.ts:569`（手机树头高度）、homestation `compose:389`、`feed:267`、`feed:306`（手机宽度，`6544202b8` 改 app frame 之后）、`desktop-i18n.spec.ts`（别处的键缺翻译）。
- tools：`uv run python -m unittest discover -s tools/tests -p 'test_*.py'` 152 条。
- 真实模型回放（经本机 Zone 的 AICC）：

| 样例 | 结果 | token | 用时 |
| --- | --- | --- | --- |
| `a_topic_issue_comes_out_when_there_is_material` | 过：装包、建工作区和文件夹、`template create`、6 次 `text replace`、给 2 条改名、删 9 个用不上的块、2 张图、`cat` 核对、加 `topic:` 规则、写回 `paper` / `last`、一条日志、一条通知；没搜索 | 197,551 | 98 s |
| `a_topic_issue_with_nothing_new_is_skipped` | 过：搜了一次，`log.jsonl` 记 `skipped` 和原因，没建画布、没通知 | 120,411 | 42 s |
| `a_scan_backlog_narrows_a_wide_rule`（既有） | 过：检查脚本 `scan` 部分重构后照旧 | 190,217 | 52 s |

### 11.5 真实 Zone（本机 test.buckyos.io）

部署：websdk `pnpm run build` → `uv run buckyos-build.py` → `./build_aios --local-test` → `uv run start.py`。主 Agent `jarvis.test.buckyos.io` 的 HomeStation Goal（`g-k3e787f1e24d30428381e314e`）重启后被改写成策略 2：skills 有 `topic_desk`，`topic-scan` 装好并在容器里跑通。Topic 用 Spider 单 V1 留下的 Thread `th-22fb45a3aa044273`（太空探索与天文新发现，4 条，来自 Hacker News 和已删掉的 Solidot）。

| 编号 | 结果 |
| --- | --- |
| HS1 | 手机宽度（390）真实 Zone 上 Thread 页显示“每天 9:20 出一期 · 时区：Pacific/Honolulu”、补充偏好、“还没有出刊”、修改 / 停止跟进 |
| V1、S0-1 | 用 `threads.set_follow` 设 `morning`、`20 9 * * *`。09:30 的检查以 `topics: … issue 20261130-0920 (morning) is due …（missed, not made up for: 20261129-0920）` 唤醒（前一天那期记“错过”，不补）。一次 Activation 158 s、190,116 token：装 `paper` 包、`ws-ensure` 建“阅读画报”工作区 `ws_26112n1k`、Topic 文件夹（id 即 Thread id）和月份文件夹、`template create`、填期头 / 导语 / 一段两条 / 分析、删掉用不上的块、引用一张 1280×720 的图、加 `topic:` 标签规则、写回 `follow.paper` / `follow.last`、`log.jsonl` 一行、一条通知（native 送达，链接到画布）。0 次搜索：已有材料够；没用主人已删掉的 Solidot 来源的两条。手机上无横向滚动、无占位文字。Thread 页显示最新一期和链接 |
| V8 | 主人 `aiws library list`：`owner: devtest`，`paper.buckyos.bns.did` 0.1.0（`morning` / `season`）——是 Agent 装的 |
| V7 | 主人 `aiws acl-edit set @topic-space-friends <Topic 文件夹> --allow read,comment`：返回 `linked` 带上了第一期的内容文件夹。dvinvitee 在手机上打开第一期：内容和图片都在；块菜单里“评论”可用，界面上写了一条提问 |
| V5 | 把出刊时间改成 09:50（`follow.paper` / `last` 保留）。10:00 的检查唤醒第二期：Goal 发现 `topic-scan` 数评论一直出错（见下“DV 中发现”），自己改了作业（装成 v2），用了 347,820 token（超过每次 30 万的预算），没来得及登记。10:30 按“没完成的再唤醒一次”再醒（理由带 `try 2`），53 s、161,163 token：没有新材料，`log.jsonl` 记 `skipped` 和原因、一行 `mode: notes` 把朋友的问题留给下一期；没建画布、没通知 |
| V1（续） | 第二期跳过后，第一期内容不变（两条），朋友的评论仍锚在那一块 |

**DV 中发现并修了的**

- **D1** `topic-scan` 调 `buckyos aiws notes … --output json`，CLI 没有 `--output`，报 `UNKNOWN_OPTION`，从有画报起评论一直数不出来（`metrics.topics[].error`）。回放的桩不认参数，没测出来。去掉这个参数（`goal_jobs/topic_scan/topics.ts`、`topics_test.ts`），Deno 11 条通过。Zone 上的 Goal 已自己修了它那份作业；包里的版本变了，但 Agent 改过的作业不会被覆盖。
- **D2** 第二期跳过前没有搜索，朋友的问题也就没去查（回放里跳过前搜了一次）。`topic_desk` 改为：因为材料不够而跳过之前必须搜过（两路都不通除外），评论里有问题时先为它搜；收尾清单同步。没有重跑真实 Zone。

花费合计：三次 Activation 约 70 万 token（出一期 19 万、修作业 35 万、跳过 16 万）；两次出刊之间只有作业和检查在跑，`topic-scan` 不调模型（V6 的一部分）。

### 11.6 没做 / 没验

- **V2**（搜到一次性来源并在下一期回答）：真实 Zone 上两次都没搜索。`xllm --web-search`、`agent-browser` 搜索引擎结果页（`search.mjs`）、`site capture` 都只在单测和回放的桩里跑过。
- **V3**（Goal 自己加长期来源、Spider 维护 Goal 安装并通知、删了不再加回）：没跑。
- **V4**（来源新文章先进 Thread、再进下一期；Goal 重启后不补发不重复）：没专门跑；重启后不补发只在“错过”那一项上见到。
- **V6**：只看了三次 Activation 的 token，没逐步拆分哪些步骤调了模型。
- **一直用一张（season）**：只在独立后端上验了模板和更新，没有真实模型的回放，也没在 Zone 上跑。
- 朋友的评论在评论面板里标签是数据 id（`c59ace7…`），不是那条新闻的标题（数据已改名）：AIWS 评论面板的显示问题，不在本单。
- 检查脚本不会因为某个 Topic 的 `error` 持续出现而唤醒（D1 是 Goal 碰巧被出刊唤醒才发现的）。要不要加，待定。
- Desktop 的规则编辑器给画布文件夹加规则时不连带内容文件夹（CLI 会），J1。
- 回放的 `buckyos aiws` 桩不拒绝未知参数（D1 因此漏掉）。
- 真机、iPad、其它浏览器没测；只用了 Chromium 模拟手机。
- websdk 没推送；buckyos 里的 CLI 分发包是本机从源码构建的。
- 同一个工作树里 `src/frame/desktop/src/components/conversation/history/{ConversationHistoryPane.tsx,data-source.ts,types.ts}` 和 `tests/e2e/pages/messagehub-media-layout.spec.ts` 的改动是同机别的会话在 11-30 07:59–08:14 做的，不属于本单，提交时别混进来（本机部署的 Desktop 里带上了它们）。
