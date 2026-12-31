# 开发工作区模板

工作区模板把一个做好的 AiWorkspace 工作区变成可以反复新建的起点：画布、表格、文字和控件都在里面，新建时填几个参数就能用。这篇按三个层次讲怎么做模板，每一层都写清楚要准备什么、怎么开发调试、以后怎么改。第一层不需要写代码，后两层写给会写 [AiWorkspace 扩展](app-aiws-extension.md)的开发者。

## 先选一层

模板是工作区的一份快照。用它新建出来的工作区是独立的一份，从此和模板没有关系，你再改模板，已经建好的工作区不会跟着变。三个层次的差别主要在“以后还能改到什么”：

| | 1. 保存成模板 | 2. 带自定义控件的模板 | 3. 当作 App 的模板 |
| --- | --- | --- | --- |
| 适合 | 把自己的工作区给同事、给下次用 | 自带的控件不够用，要自己写几个 | 整个工作区就是一个应用，有很多宏（许愿格生成的程序）、联动和状态 |
| 怎么做 | 在界面里点“保存为模板…” | 一个工作区，加上控件的源码目录 | 用脚本生成整个工作区 |
| 已经建好的工作区 | 不升级 | 只有控件能升级，画布和数据不变 | 控件能升级，画布和数据由你写的升级脚本处理 |
| 本文的例子 | 小组看板 | 小组看板加一个进度控件 | 同一个看板改用脚本生成 |
| 完整的例子 | | [城市讲堂](../../src/frame/aiworkspace/examples/registration/) | [团队旅行](../../src/tools/buckyos-agent/aiws-packages/team-trip/) |

从第一层开始，不够用再往下走。大多数带控件的模板停在第二层就够了。第三层的升级脚本要一直维护下去，只有确实需要改动用户已有的画布和数据时才值得。

## 准备环境

第一层只要一个能登录的 Zone。第二、三层还需要：

- 一个有管理员权限的开发 Zone，以及 `buckyos` CLI 和 SDK，见[搭建开发环境](dev-environment.md)。不要用保存日常数据的 Zone 调试；
- 一个项目目录，控件源码和脚本都放在里面，纳入版本管理。

下文的命令写成 `buckyos …`。CLI 装在项目里时换成 `npx buckyos …`，并按搭建开发环境一篇加上 `--profile` 和 `--session-token-file`。CLI 只往当前目录里写文件，所以都在项目目录下执行。

## 第一层：把工作区保存成模板

### 在内容里写参数

先像平常一样做好一个工作区。新建时要换掉的文字写成 `{{params.名字}}`，例如把画布标题写成 `{{params.team}} 看板`。名字用小写字母开头，后面可以有小写字母、数字和下划线。

这些地方可以写：

| 位置 | 例子 |
| --- | --- |
| 画布和 Block 的标题 | `{{params.team}} 看板` |
| 富文本正文 | 欢迎加入 **{{params.team}}**！本期共 {{params.weeks}} 周。 |
| 标签的文字、Block 和容器的其他属性 | `{{params.team}} 加油` |
| 许愿格的提示词和背景说明 | 为 {{params.team}} 写一份周报 |
| 表格里的文字 | 给 {{params.team}} 定开会时间 |
| 表和列的名字 | `{{params.team}} 待办` |

几点要注意：

- 在富文本里，整个占位符要保持同一种格式。把 `{{params.team}}` 整个加粗没有问题，只加粗其中的 `team`，它就不会被替换。
- 参数可以是文本、数字或布尔值。写进标题、正文和表格时都变成文字。在 Block 的属性里，如果整个值就是一个占位符，会保留原来的类型，所以数字属性可以写成 `{{params.weeks}}`。
- 新建的人没有填、参数又没有默认值时，占位符变成空白。
- 批注、便签和图片里的文字不替换。

### 保存

打开这个工作区，在主菜单“画布”里点“保存为模板…”：

1. 勾选要带上的画布。画布上显示的数据和用到的控件自动带上，其他数据在“一并带上的数据”里勾选。
2. 填模板名称、标识和说明。“分类”选用来新建工作区的那一项。
3. 在“参数”里点“添加参数”，把内容里用到的每个名字都加上，写好显示名和默认值，最多 16 个。
4. 有些表里是你自己的数据，不想带给别人，就在“新建时清空的表”里勾上。
5. 填包名和版本，点“存入我的库”。

然后在工作区列表点“新建”，在“模板”里选它，填好参数，检查新工作区里有没有漏掉的 `{{params.…}}`。

要给别人用，在同一个对话框里生成 `.pikg` 文件，对方的 Zone 管理员安装后就能在“模板”里看到它。

### 以后怎么改

保留写着占位符的那个原工作区。从模板新建出来的工作区里，参数已经换成了具体的文字，不适合再拿来做模板。

改完原工作区后再保存一次，版本号要比上次大，同一个版本号不能存两份不同的内容。已经建好的工作区不变，之后新建的用新版本。

### 用命令行做同样的事

```bash
buckyos aiws ws-ensure team-kit --title "小组看板"          # 返回 workspace_id，下文记作 $WS
buckyos aiws new /surfaces --workspace $WS --canvas --id board --title "{{params.team}} 看板"
buckyos aiws add board --workspace $WS --title "欢迎" --text "欢迎加入 **{{params.team}}**！本期共 {{params.weeks}} 周。"
buckyos aiws place todo --workspace $WS --surface board --title "{{params.team}} 待办"

buckyos aiws template export --workspace $WS --surfaces board --id team-board --title "小组看板" \
  --param team:string:我们组,weeks:number:8 --name team-kit --version 1.0.0 --out ./pack --install

buckyos aiws template create team-kit#team-board --title "三年二班" --param team=三年二班,weeks=6
```

`template export` 的其他选项，以及新建时要填整份数据的“场景模板”，见 [AiWorkspace 扩展：模板](app-aiws-extension.md#模板)。

## 第二层：带自定义控件的模板

自带的控件不够用时，自己写一个放到画布上，再保存成模板。控件随模板走，用模板的人不用单独安装。控件怎么写见 [AiWorkspace 扩展](app-aiws-extension.md)，这一节只讲它和模板放在一起时的开发过程。

你要维护两样东西：一个**源工作区**，画布和数据在里面改；一个**控件源码目录**，控件在里面改。

### 写一个控件

下面的 `team-progress` 统计任务表。目录 `controls/team-progress/` 里有两个文件。`component.json`：

```json
{
  "manifest_version": 1,
  "ident": { "author_did": "did:bns:alice", "name": "team-progress" },
  "kind": "declarative",
  "title": "进度",
  "accepts": ["buckyos.table-source"],
  "allow_no_source": true,
  "default_size": { "w": 260, "h": 160 },
  "bindings": { "tasks": { "accepts": ["buckyos.table-source"], "required": true, "title": "任务表" } },
  "entry": "declarative.json"
}
```

`declarative.json`：

```json
{ "layout": "stack", "items": [
  { "kind": "metric", "label": "任务", "bind": "tasks.count" },
  { "kind": "bar", "label": "按状态", "bind": "tasks.status" } ] }
```

构建进源工作区，放到画布上：

```bash
buckyos aiws build ./controls/team-progress --workspace $WS      # 返回定义的 def_entity_id，下文记作 $DEF
buckyos aiws place did:bns:alice#team-progress --workspace $WS --surface board --bind "tasks=<任务表的实体 id>"
```

任务表的实体 id 在上一节 `place todo` 的返回里，`bindings.items.entity_id` 就是。

### 开发循环

```mermaid
flowchart LR
  A["改控件源码或源工作区"] --> B["aiws build<br/>在源工作区里看效果"]
  B --> A
  B --> C["template export --install<br/>开发版号加一"]
  C --> D["新建一个工作区<br/>检查参数和布局"]
  C --> E["升级一个旧工作区<br/>ext-upgrade"]
  D --> A
  E --> A
```

- **平时只用前两步**。改完源码执行一次 `aiws build`，源工作区里的实例立刻更新，不需要重新导出模板。
- **改了参数、布局，或者准备发布时，再导出并新建一次**。占位符只在新建时替换，在源工作区里看不到效果。
- **控件已经有人在用时，还要试升级**，步骤见下一节。

每次导出都要换版本号。开发时用带后缀的版本，例如 `1.1.0-dev.1`、`1.1.0-dev.2`，最后发布 `1.1.0`。按语义化版本的规则，它们一个比一个新，所以每次导出都能直接盖过上一次：

```bash
buckyos aiws template export --workspace $WS --surfaces board --id team-board --title "小组看板" \
  --param team:string:我们组,weeks:number:8 --name team-kit --version 1.1.0-dev.1 --out ./pack --install
buckyos aiws template create team-kit#team-board --title "试用" --param team=试用
```

开发版只存进自己的库，不要发给别人。

### 升级已经建好的工作区

库里有了新版本，已经建好的工作区不会自动变。在工作区里升级控件：

```bash
buckyos aiws ls /data/extensions --workspace <工作区 id>                  # type 是 def 的那一项就是控件的定义
buckyos aiws ext-upgrade $DEF --workspace <工作区 id> --dry-run           # 先看会发生什么
buckyos aiws ext-upgrade $DEF --workspace <工作区 id>
```

在 Desktop 里，打开这个工作区会提示有控件可以升级，在“工作区控件”里点“全部升级…”。

升级只影响控件：

| 会变 | 不会变 |
| --- | --- |
| 控件的源码、样式、资源和行为 | 画布上有哪些 Block、怎么摆放 |
| 控件声明的属性、绑定和事件 | 每个实例自己的属性和绑定的数据 |
| | 表的列和行、富文本、权限 |

比如新版模板的画布上多了一段“约定”，它只出现在之后新建的工作区里，旧工作区升级控件后也不会有。需要把它补给旧工作区，就进入第三层。

另外几种情况：

- **用户在自己的工作区里改过这个控件**：升级返回 `EXT_LOCAL_CHANGES` 并列出改过的文件，加 `--force`（Desktop 里是“替换我的改动”）才覆盖。
- **新版本删除或改名了实例在用的属性、绑定或事件**：升级会被拒绝并指出受影响的实例，要用 `--migration` 给出迁移，写法见 [AiWorkspace 扩展：升级](app-aiws-extension.md#升级)。能保留旧名字就保留，省得每个用户都要迁移。`template export` 目前不能把迁移写进包里，需要自己把迁移文件交给升级的人。
- **包名不一样**：用 `--install` 存进自己库里的包名是 `team-kit`，从 `.pikg` 安装得到的是 `team-kit.alice.bns.did`，系统把它们当成两个包。拿开发版升级一个用正式包建的工作区，要加 `--pkg team-kit`。
- **工作区是旧版系统建的**：控件上没有记录来自哪个包，第一次升级要写 `--pkg <包名> --force`，之后就正常了。

### 完整的例子

[`examples/registration/`](../../src/frame/aiworkspace/examples/registration/) 是一个活动报名模板：一张场次表、一张会场地图，加一个 HTML 控件负责切换场次、占用名额和生成场次页。[`activity-template.spec.ts`](../../src/frame/desktop/tests/aiworkspace/activity-template.spec.ts) 从构建控件开始，一直测到两个人同时报名。

## 第三层：当作 App 的模板

当画布之间有跳转，许愿格里有生成好的宏，表里的数据驱动整个界面，这个模板就已经是一个应用了。它和前两层有两点不同：

- **工作区由脚本生成**，不再手工维护源工作区。布局、表结构、控件和宏都写在源码里，改动能审查，也能重复构建出同样的结果。
- **已经建好的工作区可以升级**。你写一个升级脚本，找到能认出来的 Block，把它们改成新版本的样子。

### 源码目录

```
team-kit/
├── package.json         { "type": "module" }，依赖 buckyos
├── controls/team-progress/
├── kit.mjs              模板里有什么：实体 id、表结构、画布
├── make.mjs             按 kit.mjs 搭出一个干净的工作区
├── upgrade.mjs          正式升级脚本：上一个发布版 → 这一版
├── upgrade-dev.mjs      开发期升级脚本，发布前删掉
└── pack/                template export 的输出，不进版本库
```

脚本通过环境变量连接 Zone：

```bash
export AIWS_ENDPOINT=http://test.buckyos.io/kapi/aiworkspace
export AIWS_TOKEN=$(cat .dv-session-token)
```

### 生成脚本

`kit.mjs` 是模板的内容。生成脚本和升级脚本都引用它，两边不会写出两个样子：

```js
import { buckyos, canvasCreate, markdownToBlocks } from 'buckyos/node'

const client = new buckyos.kRPCClient(process.env.AIWS_ENDPOINT, process.env.AIWS_TOKEN)
export const aiws = {
  async call(method, params) {
    const result = await client.call(method, params)
    if (result.ok === false) throw new Error(`${method} ${JSON.stringify(result)}`)
    return result
  },
}

const ref = entity_id => ({ entity_id })
const option = (option_id, label) => ({ option_id, label })
const status = { field_id: 'status', name: '状态', type: 'select', options: [option('todo', '待办'), option('done', '完成')] }

// 1.2.0 新增，升级脚本也用这几项
export const sorts = [{ field_id: 'status', direction: 'asc' }]
export const owner = { field_id: 'owner', name: '负责人', type: 'person', nullable: true }
export const rules = order_key => [
  { op: 'entity.create', entity_id: 'rules-d', type_id: 'buckyos.richtext', parent_id: 'board-content', order_key: 'b', name: '约定',
    payload: { content: { type: 'doc', content: markdownToBlocks('每周一更新状态。', 'rules') } } },
  { op: 'entity.create', entity_id: 'rules', type_id: 'buckyos.cell', parent_id: 'board', order_key,
    payload: { view: { type: 'richtext' }, title: '约定', source_ref: ref('rules-d') } },
]

export const operations = definition => [
  ...canvasCreate('surfaces', '{{params.team}} 看板', { id: 'board' }),   // 同时建好内容文件夹 board-content
  { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', parent_id: 'board-content', order_key: 'a', name: '任务',
    payload: { title_field_id: 'title', fields: [{ field_id: 'title', name: '标题', type: 'text', required: true }, status, owner] } },
  { op: 'entity.create', entity_id: 'progress', type_id: 'buckyos.cell', parent_id: 'board', order_key: 'a',
    payload: { view: { type: 'declarative' }, title: '进度', def_ref: ref(definition), bindings: { tasks: ref('tasks') } } },
  { op: 'entity.create', entity_id: 'task-list', type_id: 'buckyos.cell', parent_id: 'board', order_key: 'b',
    payload: { view: { type: 'table' }, title: '任务', source_ref: ref('tasks'), sorts } },
  ...rules('c'),
]
```

`make.mjs` 建一个空工作区，构建控件，一次提交写入全部内容：

```js
import { readdir, readFile } from 'node:fs/promises'
import { commitOps } from 'buckyos/node'
import { aiws, operations } from './kit.mjs'

const dir = new URL('./controls/team-progress/', import.meta.url)
const names = (await readdir(dir)).filter(name => !name.startsWith('.'))
const files = await Promise.all(names.map(async name => ({ name, base64: (await readFile(new URL(name, dir))).toString('base64') })))

const { workspace_id } = await aiws.call('ws.create', { title: '小组看板（构建）' })
const { def_entity_id } = await aiws.call('ext.build', { workspace_id, id_seed: 'team-kit', files })
await commitOps(aiws, workspace_id, operations(def_entity_id), { message: '生成模板' })
console.log(workspace_id)
```

生成、导出、新建：

```bash
WS=$(node make.mjs)
buckyos aiws template export --workspace $WS --surfaces board --id team-board --title "小组看板" \
  --param team:string:我们组 --name team-kit --version 1.2.0-dev.1 --out ./pack --install
buckyos aiws template create team-kit#team-board --title "试用" --param team=试用
```

写生成脚本时守住一条：**实体 id 是模板和已有工作区之间唯一的联系，发布以后不能改**。

- 自己指定每个实体 id，不要用随机生成的。新建工作区时 id 原样保留，升级脚本靠它找到对应的 Block。
- 构建控件时传固定的 `id_seed`，定义的 id 才会每次相同。
- 富文本给 `markdownToBlocks` 传第二个参数，固定段落 id。

这样，同一份源码无论生成几次，导出的模板摘要（`template.digest`）都一样。发布前可以生成两次比对，不一样就说明有地方用了随机值。导出以后，构建用的工作区就可以删掉。

### 开发循环：两个起点

改完源码后，按你改的内容选从哪里开始看：

| 你在改 | 从哪里开始 | 怎么做 |
| --- | --- | --- |
| 布局、参数、新建时的流程 | 用当前开发版新建的工作区 | 生成 → 导出 `-dev.n` → 新建 |
| 升级 | 用**上一个发布版**建的工作区的副本 | 复制一份 → 升级控件 → 运行 `upgrade.mjs` |
| 想继续用手上的开发版工作区，里面已经填了测试数据 | 这个工作区本身 | 运行 `upgrade-dev.mjs` |

发布每个版本后，用它建一个工作区，填上有代表性的数据，一直留着。测试升级时在 Desktop 的主菜单里点“复制为新工作区”，在副本上反复试，原来那份不动。你的库里每个包只保留一个版本，装了新版本以后就没法再用旧版本新建了，所以这一步不能事后补。

### 正式升级脚本

假设 1.1.0 已经发布，1.2.0 加了三样东西：任务表多一列“负责人”，任务列表按状态排序，画布上多一段“约定”。`upgrade.mjs` 把 1.1.0 建的工作区补成这个样子：

```js
//   node upgrade.mjs <workspace_id>            只预览
//   node upgrade.mjs <workspace_id> <digest>   执行预览过的修改
import { isDeepStrictEqual } from 'node:util'
import { AIWS_PROTOCOL_VERSION, fieldAdd } from 'buckyos/node'
import { aiws, owner, rules, sorts } from './kit.mjs'

const [workspace_id, confirmed] = process.argv.slice(2)
const { epoch, head_seq, from_template } = await aiws.call('ws.get_info', { workspace_id })
// 复制出来的工作区没有 from_template，只能靠下面的实体 id 辨认
if (from_template && from_template.template_id !== 'team-board') throw new Error('不是用 team-board 模板建的工作区')
if (from_template?.version.includes('-')) throw new Error(`${from_template.version} 是开发版，正式脚本不处理`)

const MISSING = 'missing', DELETED = 'deleted'
const read = entity_id => aiws.call('doc.read', { workspace_id, entity_id }).catch(error => {
  if (error.message.includes('TARGET_DELETED')) return DELETED
  if (error.message.includes('NOT_FOUND')) return MISSING
  throw error
})
const [board, tasks, list, note] = await Promise.all(['board', 'tasks', 'task-list', 'rules'].map(read))
if (!board.content || !tasks.content) throw new Error('没有 team-board 的画布或任务表')

const operations = [], skipped = []
if (!tasks.content.fields.some(f => f.field_id === owner.field_id)) operations.push(fieldAdd(tasks, owner))

if (!list.content) skipped.push('task-list：用户已删除')
else {
  const { payload, key_revs } = list.content
  // 1.1.0 没有写 sorts，有别的值就是用户自己排的
  if (!payload.sorts) operations.push({ op: 'entity.set_keys', entity_id: 'task-list', keys: [{ key: 'sorts', value: sorts, expect: { rev: key_revs.sorts ?? 0 } }] })
  else if (!isDeepStrictEqual(payload.sorts, sorts)) skipped.push('task-list：保留用户的排序')
}

if (note === MISSING) operations.push(...rules('c'))
else if (note === DELETED) skipped.push('rules：用户已删除')

if (!operations.length) console.log({ status: 'up_to_date', skipped })
else {
  const request = { protocol_version: AIWS_PROTOCOL_VERSION, workspace_id, epoch, idempotency_key: `team-kit-1.2.0-${head_seq}`,
    message: '升级到 team-kit 1.2.0', operations }
  const plan = await aiws.call('doc.prepare', request)
  if (plan.status !== 'ok') throw new Error(JSON.stringify(plan))
  if (!confirmed) console.log({ status: 'preview', digest: plan.request_digest, operations: operations.map(o => `${o.op} ${o.entity_id ?? o.source_id}`), skipped })
  else if (confirmed !== plan.request_digest) throw new Error('预览之后工作区变了，请重新预览')
  else {
    const result = await aiws.call('doc.commit', request)
    if (result.status !== 'accepted') throw new Error(JSON.stringify(result))
    console.log({ status: 'accepted', commit_id: result.commit_id, skipped })
  }
}
```

在上一个发布版的副本上运行，先升级控件，再升级内容：

```bash
buckyos aiws ext-upgrade $DEF --workspace $COPY --pkg team-kit
node upgrade.mjs $COPY              # 看 operations 和 skipped
node upgrade.mjs $COPY <digest>     # 确认后执行
```

脚本里的几条规则，换成你自己的模板时也要守住：

1. **只处理发布过的格式。** 开发版天天在变，正式脚本里不要留它的分支。否则每个没人用过的中间格式都会变成你要一直维护的代码。
2. **只改认得出来的内容。** 用实体 id 找到 Block，再确认它的值还是旧版本写进去的样子，才去改。用户改过的保留，记进 `skipped` 告诉他。
3. **区分“没有”和“被删了”。** `NOT_FOUND` 表示旧版本里没有这一项，可以补上。`TARGET_DELETED` 表示用户删掉了，不要再加回来。
4. **先预览，确认后一次提交。** 预览返回的摘要绑定了工作区当时的状态，中间有人改过就要重新预览。所有修改放在一次提交里，要么全部生效，要么都不生效。
5. **可以重复运行。** 第二次运行应当返回 `up_to_date`。
6. **比较值的时候按结构比较。** 服务保存 JSON 时会重新排列键的顺序，比较 `JSON.stringify` 的结果会误判成“用户改过”。

新建时的占位符不会在升级时替换，工作区里也没有保存当时填的参数。新增的内容如果要用到小组的名字，从画布标题之类的地方读。

下一次发布 1.3.0 时，保留从 1.1.0 升到 1.2.0 的步骤，在后面接上 1.2.0 到 1.3.0 的步骤。

### 开发期升级脚本

开发中间改了格式，手上的测试工作区就旧了。多数时候直接新建一个更快。如果里面的数据重新填很麻烦，写一个只给自己用的转换：

```js
// 1.2.0-dev.1 里“约定”的 id 是 note，dev.2 改成了 rules。1.2.0 发布前删掉这个文件
import { commitOps } from 'buckyos/node'
import { aiws, rules } from './kit.mjs'

const workspace_id = process.argv[2]
const note = await aiws.call('doc.read', { workspace_id, entity_id: 'note' })
await commitOps(aiws, workspace_id, [{ op: 'entity.delete', entity_id: 'note', expect: { rev: note.life_rev } }, ...rules('c')], { message: '开发期转换' })
```

它只服务你手上的几个工作区，不用考虑用户改过什么，也不用预览。放在单独的文件里，发布前删掉，不要合并进 `upgrade.mjs`。

### 完整的例子：团队旅行

[`team-trip/`](../../src/tools/buckyos-agent/aiws-packages/team-trip/) 使用五张初始画布、共享数据表和一个多用途 HTML 控件。

| 文件 | 内容 |
| --- | --- |
| `make.ts` | 生成脚本。它启动一个临时的 aiworkspace 服务，搭好工作区再导出，不需要 Zone；内容变了会自动增加 `app.json` 里的补丁版本号 |
| `src/` | 控件的源码，由 `make.ts` 拼成一个控件；`src/schemas/` 和 `src/creation.ts` 是新建向导要填的数据 |
| `controls/`、`templates/`、`aiws-manifest.json` | 生成的结果，不要手工修改 |
| `upgrade.ts` | 升级脚本，同样是先预览、再带着摘要执行 |
| `src/preparation.js`、`src/prep-agent.js` | 意图表单、任务快照、分支、地点选择与草案编辑 |
| `src/adoption.js`、`src/bookings.js` | 分版本报价、正式采用、预订核对与历史记录 |
| `src/materials.js`、`src/pages.js` | 素材选择、地点笔记、共享日页和手册 |
| `*_test.ts` | 模板及升级回归测试 |

从 0.1.34 起，`trip` 表的 `summary` 行和各条 `drafts` 记录都可以在已有的 `style` JSON 中保存当天标题。例如 `{"days":{"D1":{"title":"老城漫步","color":"#087965"}}}`。行程横幅、日期列表和手机大纲共用 `src/plan-model.js` 的 `planDayInfo`。非空标题优先显示，省略或留空时按当天活动生成。更新时保留其余主题设置。0.1.33 工作区升级 `journey` 控件即可，无需改表。

0.1.32 通过 `page-prep` 的 `visible_when_populated` 控制初始画面。大纲只保存无序的地点 ID。每份草案有输入快照和独立的标准树表视图，表的筛选条件、分区和新建默认值使用同一个草案 ID。只在采用时向正式的 `plan` 和 `choices` 写入映射后的树。预算分析使用独立的 `budgets` 和 `quotes`，关闭记账的工作区也保留这些表。扩展包的宿主接口版本仍为 HTML 8，完整交互需要支持 `aiws.sendToAgent`、`aiws.focusBlock`、树表分区和画布可见性规则的 Desktop。

`make.ts` 用到的 `aiworkspace` 和 `nfs_server` 两个程序要从 BuckyOS 源码构建，适合在这个仓库里开发的人。第三方开发者连开发 Zone 就行，像上面的 `make.mjs` 那样。

### 开发模板示例

预装包 `vibe-coding.buckyos.bns.did#vibe-coding` 是“VibeCoding 控制台”。它在 `category` 中声明 `workspace`，用 `meta.topic` 的 `development` 进入“开发”分类。模板里没有 HTML 控件（`controls` 为空），每个页面都由标准表格、文档、便签和按钮组成，使用者可以在画布上继续改。源码在 `src/tools/buckyos-agent/aiws-packages/vibe-coding/console/`，可以照着做：

- **按钮**绑定[前端宏](app-aiws-ui-macros.md)，读取页面上选中的记录，弹窗确认，再写表、按样板建页或启动一个后台宏。同一个宏用不同的预设值就是不同的入口，例如“集成测试”和“发布测试”。
- **样板**是普通画布。“新建版本”和“开始开发”用 `ui.createPage` 复制它，使用者改了样板，以后建的页面就跟着变。
- **后台宏**只声明命令、版本、资源别名和次数。模板不带授权、设备标识和账号，由工作区主人在“系统命令与资源”里绑定，再发布。
- **历史**写进普通的表，用 `run_id` 对应一次运行，`ui.openRun` 打开它的详情。
- **导出**时用 `data: ["records", "macros"]` 带上没有放在画布上的空表和宏。`make.ts --refresh` 建一个临时工作区、写入源码、导出并整体替换预装快照。内容变化时先提高 `console/app.json` 的版本。

包里的设备工具 `device/workspace.py` 是源码，不会随模板安装到设备。需要设备程序的模板应当像它一样写明来源、版本和摘要的核对方法，并在工具太旧时让宏停下来说明原因。

#### 0.1.x 旧工作台

以下说明用 HTML 控件实现的旧版工作台，供维护存量工作区时参考。它的快照在 `legacy/`，源码在 `src/`，不再预装。初始化向导在主画布中运行，保存主仓库和手动创建需求都无需后台宏。导出时用 `data: ["req-docs"]` 带上尚未被需求画布引用的空文档目录。

生成器用 `ext.build` 构建按钮和 HTML 控件，分别用 `ext.export_template`、`ext.export` 导出工作区快照和控件源码。按钮发事件，由绑定的宏按主人批准的版本调用命令。Desktop 负责确认、进度、取消和写回冲突。主人可通过“设置自动化”按功能选择未发布的宏，同一资源只绑定一次。确认后先保存授权，再逐个发布，已经发布的版本和成员设置保持原样。

工作台控件通过 `aiws.openCommandGrants(repos)` 提供仓库名。Desktop 根据 Agent 的运行环境预选设备、填入可用的设备标识和配置 ID，并让主人核对系统账号和仓库范围。多个新资源可以共用账号和仓库，也可以单独修改。模板中不要写入作者的设备标识、配置 ID 或系统账号。

0.1.25 的“核对设备与授权”曾分别绑定 `github.bundle` 和 `coding.project`。试用版 0.1.26 改为开发设备上的显式项目工具。升级时预览变更、核对定制草稿，保留在途任务的设备、根目录和工作树。旧版隐式导入会返回 `COMMAND_REBIND_REQUIRED`，需重新绑定并发布。旧作业权限不能转换为程序执行权限。

0.1.24 的 `macro-sync` 通过 `github.issues@1` 逐批读取 GitHub。首次省略 `since`，之后以最近一次完整同步的时间回退 60 秒查询变更。整轮保持查询条件不变。收到 `truncated: true` 时，将原始 `items.length` 加到 `offset`，再请求下一批。跳过的 PR 和交付 Issue 也占位置。未完成时将续读位置和本次已读条目一起写回，读完后才推进时间。旧工作区需更新命令契约并重新发布“同步 Issue”。

0.1.23 把产品主仓与主 Issue 仓库分开。工作台只保存产品入口、用户选择和实际回执。主仓的 `.aiws/prepare` 根据版本和任务返回仓库与目录布局，入口约定见 `src/tools/buckyos-agent/aiws-packages/vibe-coding/README.md`。简单单仓项目可省略脚本。

- 试用版 `macro-project` 只调用 `external.run@1` 的 `dev` 资源。设备上事先安装项目工具，配置已有仓库。项目工具读取固定的入口提交，主人核准脚本后再预览依赖。整组同步成功才写入版本记录。
- 三个分析宏共用版本目录，只读运行。批准时冻结任务 ID、英文名、脚本提交、启动位置和逐仓角色。沿用旧基线需明确确认。`macro-step` 只传结构化清单，由项目工具保留本地提交。推送和创建 PR 分别使用 `publish`、`proposal`，由主人单独授权。只读依赖按批准提交参加验证，交付只取实际改动的分支。
- `macro-lifecycle` 负责原设备检查、交接和回收。设备在执行时重新校验授权和目录归属。控件不能指定绝对路径、传递凭据或上传脚本。升级旧工作区还需迁移表字段、已有任务和宏草稿，主人复核授权后重新发布。

### 给后台宏申请系统命令

原生指令使用 Zone 的 kRPC 和资源权限。需要保存大对象时，让服务写入分布式桶，宏保存对象引用。使用引用仍需当前读权。

需要调用设备程序时，模板只声明 `{id: "external.run", version: 1, resource: "dev", max_calls: 1}`。主人绑定程序和固定参数，可用 `{"param":"project","type":"id"}` 声明一个参数位置，类型还支持带 `values` 的 `enum` 和单个对象 `json`。运行时调用 `await aiws.buckyos.command("external.run", {resource:"dev", project:"demo"})`。先检查回执的 `state`、`exit_code`、`signal` 和 `stdout_truncated`，再按项目约定解析输出。非零退出码由宏处理。绑定示例和限制见 [SDK 说明](../../src/frame/aiworkspace/aiws/README.md)。

交接文件另声明 `file.copy@1`，传入已批准的资源别名、文件的 64 位小写十六进制 `sha256` 和可选的 `size`。两端各自核对配置、账号、根与文件权限。相对路径只能固定或以单独的 `{sha256}` 文件名结尾。核对 `state === "completed"`、摘要和大小后再调用下游。不要依赖 `plan.imports`。

后台宏的 v4 声明用 `commands` 列出精确的操作、契约版本、资源别名和每次运行的调用上限。模板只带申请，服务端保存主人的授权和实际绑定。只有工作区数据处理的后台宏可声明 `commands: []`。普通个人宏继续使用 v3。

例如媒体工作区要显示转码进度，可把以下代码放入许愿格的 `program/main.js`，并在输出契约里声明名为 `progress` 的富文本结果。

```js
export default async function main(aiws) {
  aiws.declare({
    inputs: {},
    commands: [{ id: 'task.get', version: 1, resource: 'transcode', max_calls: 1 }],
  })
  const { task } = await aiws.buckyos.command('task.get', { resource: 'transcode' })
  aiws.result.text('progress', JSON.stringify({ phase: task.phase, progress: task.progress }))
}
```

工作区主人在“工作区 → 系统命令与资源”里勾选该项，绑定 `task_id`，再选择执行 Agent 和限额。可选的 `children` 列出允许查询的子任务 ID，每行一个。宏要查询子任务时在调用参数中传 `child`，它必须属于该父任务且在批准清单内。随后主人在宏卡片确认发布并选择运行成员。模板导入、复制、克隆不会继承授权。新绑定或扩权需重新发布。

- 要让同一个宏在多台设备中选一台运行，声明一个 `resource` 类型的参数，见[在多台设备中选一台](app-aiws-ui-macros.md#在多台设备中选一台)。
- 运行前要读页面上选中的记录或弹窗问参数时，用[前端宏](app-aiws-ui-macros.md)收集，再启动后台宏。
- 控件事件只传业务参数。身份、Zone、会话、资源范围和确认由宿主确定。API 和参数类型见 `src/frame/aiworkspace/aiws/README.md`。
- 不能提供脚本、原始参数列表、设备路径、账号、令牌或通用转发命令。`executor.exec` 永远不可用。`buckyos aiws macro` 是人在 CLI 上管理和触发宏的入口。
- 编码预览使用模拟结果，主人的授权试跑会真实执行外部操作。给样例行加标记，并在调用命令前拒绝样例。执行失败先按操作编号查结果，写回冲突只重试写回。
- 自动采集的命令要允许定时执行。主人还要批准定时权限，再为发布版本选择周期。

### 按样板建页

工作区里反复出现的页面（每个版本一页、每个任务一页）可以做成样板：一个普通画布，或一个包含多张画布的文件夹。前端宏用 `ui.createPage` 复制它，见[脚本接口](app-aiws-ui-macros.md#脚本接口)。

- 样板的内容文件夹随画布一起复制。里面的表用 `payload.data_ownership` 决定复制方式：`own` 连同内容各有一份，`fresh` 各有一份但从空的开始，`shared` 全部页面共用。
- 样板用画布参数区分页面。`createPage` 的 `params` 写入新页的参数，表视图用 `{"$param":"task"}` 筛选。
- 表视图的 `config.create_defaults` 写新建一行时的初始值，也可以引用画布参数，例如 `{"task":{"$param":"task"}}`，在任务页新建的 TODO 就属于这个任务。
- 改样板只影响以后新建的页面，已经建好的页面不变。

### 不写宏的许愿格

有些整理工作每次的要求都不同，例如把新到的 Issue 归并成主题。在许愿格属性里勾选“由 Agent 直接做，不写宏”，每次运行都由 Agent 读输入，按当时的请求更新指定的表。属性里写明可以更新哪些表、可以改哪些列、按哪一列认出同一项。它可以加行和改行，不删行。这样的许愿格随画布复制，随模板导出，不需要主人授权系统命令。

### 规划：随包发布升级脚本

目前升级脚本不能放进 `.pikg`，用户也不能在 Desktop 里运行它，要由你把脚本交给能执行它的人，或者在对方授权后代为执行。下面几项还没有实现：

- 升级脚本随模板包发布，用户装了新版本后在工作区里预览并确认升级；
- 升级完成后更新工作区记录的模板版本。现在 `from_template.version` 始终是新建时的版本，复制出来的工作区没有这一项，所以脚本要看内容来判断升级到了哪一步。

包里现在能带的只有声明式的规则 `meta.migration`，用 `buckyos aiws template migrate` 预览和执行。它适合把固定的旧 Block 换成新 Block，见 [AiWorkspace 扩展：旧工作区首次转换](app-aiws-extension.md#旧工作区首次转换)。

## 调试和测试

| 想确认 | 怎么做 |
| --- | --- |
| 控件源码有没有写错 | `buckyos aiws build <目录> --workspace $WS --dry-run`，诊断会给出文件和行号 |
| 工作区里实际存了什么 | `buckyos aiws ls <路径>` 看结构，`read <实体 id>` 看一个实体的全部内容，`cat <数据的实体 id>` 看文字或表格 |
| 新建后占位符都替换了 | 在新工作区里执行 `buckyos aiws grep "{{params." --workspace <工作区 id>`，应当没有结果 |
| 控件里的计算对不对 | 把计算写成不依赖界面的函数，用 `node --test` 或 `deno test` 测，例如 `planning_test.ts` |
| 升级对不对 | 至少试四种工作区：没动过的、用户改过相关 Block 的、用户删过 Block 的、已经升级过的 |
| 界面 | 在浏览器里分别用电脑和手机的宽度打开 |

在 BuckyOS 仓库里开发时，还可以用 Playwright 跑完整流程。它自己启动后端和页面，不需要 Zone：

```bash
cd src/frame/desktop
pnpm exec playwright test --config=playwright.aiworkspace.config.ts activity-template.spec.ts
```

## 发布

1. 去掉版本号里的开发后缀，例如 `1.2.0-dev.3` 改成 `1.2.0`，删掉开发期升级脚本。
2. 重新生成，导出并打包：

   ```bash
   buckyos aiws template export --workspace $WS --surfaces board --id team-board --title "小组看板" \
     --param team:string:我们组 --name team-kit --version 1.2.0 --owner did:bns:alice --out ./release --pikg
   buckyos pikg info ./release/dapp_dist/team-kit-1.2.0.pikg
   buckyos pikg sign ./release/dapp_dist/team-kit-1.2.0.pikg
   ```

3. 在另一个账号或另一个 Zone 上安装（`buckyos app install <文件>`），新建一次，再升级一个旧工作区。
4. 用这个版本建一个工作区留着，下次测升级时用。

安装权限、签名和风险等级见 [AiWorkspace 扩展：安装与复用](app-aiws-extension.md#安装与复用)。

## 对应实现

- `src/frame/aiworkspace/README.md`：“Workspace templates”一节，模板的完整契约
- `src/frame/aiworkspace/store/src/template.rs`：导出、新建、占位符替换、控件的来源记录
- `src/frame/aiworkspace/store/src/ext.rs`：构建和 `ext.upgrade`
- `src/frame/aiworkspace/server/tests/ext.rs`：`template_rich_texts_are_filled_and_template_controls_upgrade` 覆盖占位符替换和模板控件升级
- `src/frame/desktop/src/app/aiworkspace/ui/extensions/SaveTemplateDialog.tsx`：“保存为模板”对话框；同目录的 `outdated.ts` 找出可以升级的控件
- `src/tools/buckyos-agent/aiws-packages/team-trip/`：团队旅行模板的生成脚本、升级脚本和测试
- `src/tools/buckyos-agent/aiws-packages/vibe-coding/`：`make.ts` 和 `console/` 演示只用标准 Block 和宏的预装模板，`src/macros.mjs`、`src/ui/project.js` 和 `src/ui/need.js` 是旧工作台的宏绑定与执行前确认
- `src/tools/finish_agent_tools_copy.py`：构建系统时把 `aiws-packages/` 下的模板打成预装包
- buckyos-websdk `src/aiws_write.ts`：`canvasCreate`、`fieldAdd`、`markdownToBlocks`、`commitOps`
- `src/frame/aiworkspace/aiws/aiws.js` 和 buckyos-websdk `cli/modules/task.ts` 提供后台宏接口及转码进度示例使用的命令
- buckyos-websdk `cli/modules/aiws.ts`：`buckyos aiws template` 命令
