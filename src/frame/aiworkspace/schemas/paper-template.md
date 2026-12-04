# 画报模板标准（`category: paper`）

建立在 aiws 模板之上的一个标准（[PIKG 类型登记表 §9.2](../../../../design/pikg/types.md#92-paper)）。系统自带的 `paper` 包按它做；别人做的画报模板也按它做，并在清单的模板条目里声明 `category: "paper"`。模板本身的格式见 [README “Workspace templates”](../README.md) 和 [template.schema.json](template.schema.json)；Agent 怎么用它出一期画报，见手册 `goal_skills/topic_desk/references/paper.md`（`src/apps/jarvis_agent/agent/` 下）。

## 1. 画报模板是什么

- 一张 flow 画布：Block 一个接一个往下排，在手机上滚动读。
- 用法是往已有工作区加一张画布（`ext.add_from_template`，命令行 `buckyos aiws template create … --workspace --parent --seed`），不用来新建工作区。
- 两种用法，由 `meta.mode` 区分：
  - `issue`：一期一张新画布（早报、晚报、第几期）。
  - `living`：一张画布一直更新（一个赛季、一件持续的事），新的在上面。
- 内容只有 rich text 和图片，不依赖控件（模板条目的 `requires.controls` 为空）。

## 2. 声明

清单 `aiws-manifest.json` 第 6 版起，模板条目的 `category` 写 `paper`：

```json
{
  "id": "morning",
  "title": "Morning paper",
  "category": "paper",
  "params": {
    "topic": { "type": "string", "title": "Topic" },
    "date": { "type": "string", "title": "Date of the issue, as the reader says it" },
    "edition": { "type": "string", "title": "Edition (morning, evening, No. 12…), may be empty", "default": "" }
  },
  "meta": {
    "kind": "reading",
    "mode": "issue",
    "roles": { "hd": "dateline, one plain line …", "lead": "the lead: 2–3 sentences …" }
  }
}
```

`snapshot`、`digest`、`requires` 等字段照模板的通用规则，导出时由 `ext.export_template` 生成。

## 3. 画布的结构

- 一个 Surface，`layout.mode` 是 `flow`。
- 每个**角色块**是一个 Cell（`buckyos.cell`，`view.type: "richtext"`），entity id 就是角色名（`hd`、`s1-i1`……）。它显示一份 rich text（`buckyos.richtext`），entity id 是 `<角色>-d`，放在画布的内容文件夹里；rich text 的名字是给人看的名字（“Section 1 story 2”）。
- 这份 rich text 只有一个段落或一个标题，它的 `block_id` 也是角色名。这样 Agent 用 `text replace <ids["<角色>-d"]> <角色>` 填它，再跑一次写的东西相同。
- 块的顺序就是阅读的顺序。画布的标题由参数拼出（`{{params.topic}} · {{params.date}} {{params.edition}}`），Agent 建画布时用 `--title` 给读者的语言里的标题，所以没有块重复标题。

## 4. 角色

**必需**的角色检测器会查（§7）；其余是模板的初始布局，Agent 按每期的内容删减或追加。

### 4.1 `issue`

| 角色 | 必需 | 类型 | 写什么 |
| --- | --- | --- | --- |
| `hd` | 是 | 段落 | 日期行，一行纯文本，不用斜体（中日韩文字没有斜体）：日期和时间、第几期、几条新闻来自几个来源 |
| `lead` | 是 | 段落 | 导语：2–3 句，这一期最重要的事；读者留下的问题在这里回答 |
| `s<n>-title` | `s1-title` 是 | 二级标题 | 第 n 栏的标题，几个字 |
| `s<n>-i<m>` | `s1-i1` 是 | 段落 | 第 n 栏的第 m 条新闻（§5） |
| `analysis` | 是 | 段落 | 粗体的“分析”（读者的语言），然后这些新闻合起来说明什么、接下来看什么 |

一期 3 栏（最多 4 栏），每栏 2–5 条。系统模板给的是 3 栏各 3 条：用不上的删，不够的在这一栏最后一条之后加。

### 4.2 `living`

| 角色 | 必需 | 类型 | 写什么 |
| --- | --- | --- | --- |
| `hd` | 是 | 段落 | 日期行，一行纯文本：跟的是什么、从什么时候开始、最后更新时间。每次更新都重写 |
| `latest` | 是 | 段落 | 粗体的“最新”和日期，然后现在的情况，2–4 句。每次更新原地重写 |
| `u1-title` | 是 | 二级标题 | 第一次更新的标题：日期和发生了什么 |
| `u1-i<m>` | `u1-i1` 是 | 段落 | 第一次更新的新闻（§5） |

以后的更新不用角色：每次更新的标题和新闻作为新的块，加在 `latest` 正下方，新的在上，旧的往下沉。

## 5. 一条新闻

一个段落：粗体的标题、2–3 句、原文链接和它的域名，各占一行（行尾 `\` 换行）：

```markdown
**道奇与山本由伸续约五年**\
道奇周日宣布与山本由伸续约五年，总额 2.1 亿美元，明年的先发轮值基本成形。\
[原文 ↗](https://www.mlb.com/news/yamamoto-extension) · www.mlb.com
```

配图是紧跟在它后面的一个单独的块，宽 400 px 以上（窄屏上铺满页面宽度，小图会显得坏了）。

## 6. `meta` 的字段

`meta` 是模板作者随模板带的 JSON 对象，最多 4 KiB。aiworkspace 服务不读它；读它的是 Agent 和安装时的检测器。

| 字段 | 必需 | 内容 |
| --- | --- | --- |
| `kind` | 是 | `reading` |
| `mode` | 是 | `issue` 或 `living` |
| `roles` | 是 | `{ <角色>: <一行说明：这个块写什么> }`，模板里每个角色块一项 |
| `workspace` | 否 | 建议放进的工作区的名字，系统模板是 `paper-reading` |
| `layout` | 否 | `flow` |
| `sections` | 否（`issue`） | 栏和新闻怎么增删 |
| `updates` | 否（`living`） | 新的更新放在哪里 |
| `fill` | 否 | 填一个角色的命令形式 |
| `picture` | 否 | 加配图的命令形式 |
| `unused` | 否 | 用不上的角色块怎么删 |

参数：`issue` 有 `topic`、`date`（读者说的日期）、`edition`（可为空）；`living` 有 `topic`。Agent 按这几个名字传参数。

## 7. 检测器

安装时（`apps.inspect` 的 `standards`）对 `category` 是 `paper` 的模板核对：

- `meta.kind` 是 `reading`；
- `meta.mode` 是 `issue` 或 `living`；
- `meta.roles` 有这个 mode 的必需角色（§4）。

缺的写进 `missing`，如 `meta.mode`、`meta.roles.lead`。没有声明 `category: paper`、`meta.kind` 却是 `reading` 的模板报 `declared: false`。结果在确认页显示，不拦安装。快照里是不是真有这些块，这一轮不查。

## 8. 系统自带的 `paper` 包

- 包是 `paper.buckyos.bns.did`，两个模板：`morning`（`issue`）和 `season`（`living`），`category` 都是 `paper`。
- 源在 `src/tools/buckyos-agent/aiws-packages/paper/`：`make.ts` 定义两个模板的块，在一个独立的 aiworkspace 里建出画布，再用 `ext.export_template` 导出成 `aiws-manifest.json` 和 `templates/<id>/`。构建时由 `src/tools/finish_agent_tools_copy.py` 打成 `aiws-packages/paper-<version>.pikg`，随 buckyos-agent 的命令分发。
- 改了模板：重跑 `make.ts` 并升 `app.json` 的版本（库拒绝同版本的新内容）。
