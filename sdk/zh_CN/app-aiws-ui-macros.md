# 前端宏：读页面、问参数、启动后台宏

前端宏是由画布按钮启动的一段脚本。它在点击者的页面里运行，读取按钮绑定的 Block，弹窗收集参数，再启动一个已发布的后台宏。这篇写给要在 AiWorkspace 里做交互按钮的开发者，读完你会知道：怎么写 `contract`、脚本能用哪些接口、按钮怎么绑定、怎么用自己的控件当弹窗，以及怎么让同一个后台宏在多台机器中选一台运行。

三种宏的分工：

| 宏 | 在哪里运行 | 用来做什么 |
| --- | --- | --- |
| 普通宏 | 发起者的浏览器或自己的 Agent | 对工作区数据做计算，把结果写回许愿格 |
| 后台宏 | 主人选定的 Agent | 用主人允许的命令访问机器或服务，关掉窗口也会继续 |
| 前端宏 | 点击者的页面 | 读选中的记录和正在填写的内容，弹窗，按样板建页，启动一个后台宏 |

前端宏没有网络，不能使用命令，也不能调用 AI。需要这些能力的步骤放进后台宏。

## 最小的例子

在数据模式点「宏」旁的 ＋，「用途」选「按钮交互：问一句，显示回答」，把代码换成下面这段并保存。

```js
export const contract = {
  dialogs: {
    ask: { title: '记一句话', fields: [{ name: 'note', type: 'line', title: '内容' }] },
  },
}

export default async function main(ui) {
  const answer = await ui.dialog('ask')
  if (answer.cancelled) return
  return ui.notice(`你写的是：${answer.values.note}`)
}
```

回到画布，点「插入… → AI → 按钮」，选择这个宏，切到运行态后点按钮。

下面的例子读表格里选中的一行，问一句附加说明，再启动后台宏。

```js
export const contract = {
  blocks: { list: { kind: 'record', title: '任务列表' } },
  dialogs: {
    ask: {
      title: '执行任务',
      submit: '下一步',
      fields: [
        { name: 'todo', type: 'record', title: '任务', readonly: true },
        { name: 'hint', type: 'text', title: '附加说明', optional: true, max: 2000 },
      ],
    },
  },
  backends: { run: { title: '要运行的后台宏' } },
}

export default async function main(ui) {
  const todo = await ui.block('list').selectedRecord()
  if (!todo) return ui.notice('请先在列表里选一条')
  const answer = await ui.dialog('ask', { todo })
  if (answer.cancelled) return
  return ui.callBackend('run', { todo: todo.record_id, hint: answer.values.hint })
}
```

按钮属性的「宏用到的内容」列出 `任务列表` 和 `要运行的后台宏`。为前者选一个表格，为后者选一个声明了 `todo`（`record`）和 `hint`（可选 `text`）参数的已发布后台宏。没绑定完时，按钮停用并写明还缺哪一项。

两个例子和一个专用对话框控件都在 `src/frame/aiworkspace/examples/ui-macros/`，Desktop 的用例直接运行这些文件。

## contract

源码导出 `contract`，这个宏就是前端宏。它必须是普通数据，最大 32 KiB。每一部分最多 16 个名字，名字用英文字母、数字和下划线。脚本只能使用 `contract` 里写明的名字，具体对象由按钮绑定。

| 部分 | 内容 |
| --- | --- |
| `blocks` | 要读的 Block：`{ kind, title?, description?, optional?, output?, shown? }` |
| `dialogs` | 弹窗：`{ title?, description?, submit?, fields }`，最多 32 个字段 |
| `backends` | 可以启动的后台宏：`{ title?, description?, params? }`。`params` 列出允许传的参数名，不写则以后台宏的声明为准 |
| `samples` | 可以复制的样板，按钮绑定到一个画布或画布文件夹 |
| `tables` | 可以写入的表 |
| `config` | 每个按钮各自的预设：`{ type, title?, description?, values?, min?, max?, default? }`，类型为 `text`、`line`、`enum`、`integer`、`boolean` |

### 从 Block 读什么

| `kind` | 接口 | 返回 |
| --- | --- | --- |
| `text` | `.text()` | 富文本（转成 Markdown）、便签或形状里的文字 |
| `record` | `.selectedRecord()` | 选中的一条记录，没有选中时为 `null`。选中多条时报错 |
| `records` | `.records()` | 选中的全部记录 |
| `form` | `.form()` | 正在填写、还没提交的表单，`{ values }`。有错误的字段时报错 |
| `output` | `.value()` | HTML 控件声明的一个输出，名字写在 `output` |

记录的形式是 `{ record_id, source_id, title, fields, notes }`，`fields` 用字段名作键，选项显示为文字。`notes` 是这条记录的讨论，含回复，按时间从早到晚排列，每条是 `{ at, by, text }`：`at` 是 ISO 时间（UTC），`by` 是发言人的名字。没有讨论时是空数组。投票、点赞这类没有文字的不算。

加上 `shown: true` 后，`record` 在没有选中记录、而这个 Block 按当前筛选只显示一条时返回这一条。`records` 返回这个 Block 显示的全部记录（最多 200 条，超出时报错）。适合“这一页就是这个任务”的页面。

读取的是按下按钮那一刻的内容。弹窗打开后再选别的行，不影响这次调用。已经读过的内容被别人改了，会先提示查看新内容再继续，已填写的不会丢。

### 弹窗字段

字段类型有 `text`（多行）、`line`（一行）、`enum`、`integer`、`boolean`、`time` 和 `record`。可用的键有 `title`、`description`、`placeholder`、`optional`、`readonly`、`values`、`min`、`max`、`default`。`min` 和 `max` 只用于 `integer` 和 `text`。`record` 字段默认只显示脚本传入的记录。脚本给了候选时，由填写的人从中选一条，返回选中的那条记录：

```js
const topics = await ui.block('topics').records()
const answer = await ui.dialog('ask', { topic: topics[0] }, { choices: { topic: topics } })
```

初始值可以是一条记录、它的 `record_id`，或表里引用记录的那一格。候选最多 200 条，按记录标题显示。`readonly` 的字段不提供选择。

`ui.dialog(name, initial, options)` 返回 `{ cancelled, values }`。没填的可选字段是 `null`。

## 脚本接口

| 接口 | 说明 |
| --- | --- |
| `ui.block(name)` | 见上一节 |
| `ui.dialog(name, initial?, { choices? })` | 弹窗，等待填写 |
| `ui.notice(text)` | 在按钮旁显示一句话 |
| `ui.save({ 表名: [{ id?, key?, fields }] })` | 写入声明的表。`id` 改已有的一行。`key` 是任意文字，相同的 `key` 总是同一行。都不写则新增 |
| `ui.save(rows, { pages: [{ page, folder?, listed }] })` | 同一个提交里把画布放进画布导航或移出。`page` 是画布的编号，或表里引用画布的那一格。`folder: true` 指它所在的文件夹。移出后链接、搜索和「显示全部」仍能打开 |
| `ui.createPage(样板名, { key?, title?, params?, rows?, open?, link? })` | 复制样板，返回 `{ id, title, created }`。相同的 `key` 返回上次建好的那一页。`link: true` 时在按钮所在的页面放一个指向新页的链接 |
| `ui.callBackend(name, params)` | 启动绑定的后台宏，返回 `{ run_id, state: 'started' }` 或 `{ cancelled: true }`。一次点击只能启动一个 |
| `ui.waitRun(run_id)` | 等本次启动的运行结束，返回 `{ run_id, state, error }` |
| `ui.openRun(run_id)` | 打开一次运行的详情：输入、每一步的机器、输出和结束状态。编号可以来自以前记在表里的一行。关闭窗口后返回 `{ run_id, state, error }`，没结束的运行 `state` 是 `queued` 或 `running` |
| `ui.sendToAgent(text)` | 把一件事交给点击者自己的 Agent，返回 `{ cancelled }` |
| `ui.config` | 这个按钮的预设 |
| `ui.page` | 按钮所在的页面，`{ id, title, params }` |
| `ui.newPage` | 在 `createPage` 的 `rows` 里表示正在新建的页面 |
| `ui.event` | 由控件事件启动时的事件名和参数 |

`link: true` 放下的是一个普通的富文本 Block，显示那一页当前的名称，点击打开。自由画布上它排在按钮下方的第一个空位，已有的 Block 不会移动；流式页面上它排在按钮后面。它可以移动、连线和删除，删除它不影响那一页，再次用同一个 `key` 也不会重新放一个。

写入和建页使用点击者自己的权限。`createPage` 和它的 `rows` 在一个提交里完成，中途失败不会留下半成品。脚本可能因为“查看当前内容”或“返回修改”从头再运行一遍，`save` 和 `createPage` 不会因此写两次。

`callBackend` 核对参数后显示后台宏的确认窗口，列出版本、执行者和获准的命令。后台宏的声明写了 `confirm: false` 时直接启动。启动后关闭窗口不影响运行，按钮旁保留最近一次运行的入口。启动请求没有收到回复时，按钮要求先核实，不会自动再启动一次。

`sendToAgent` 用于宏做不了的事，例如检查和配置一台机器。文字先显示在弹窗里，点击者可以修改，点“发送”后才发出。消息带上工作区和按钮的链接，随后打开 Agent 面板，之后的问答都在那里进行，宏拿不到结果。文字最长 12,000 个字符。没有自己的 Agent（例如访客）或离线时报错。

需要在表里记一行运行时，前端宏和后台宏用同一个键，例如 `run_id`。两边写不同的列。前端宏写操作、对象和时间，后台宏写结果。后台宏不会覆盖启动以后被别人改过的单元格，写同一格会得到 `REVISION_CONFLICT`，需要人选择“重新写入结果”或“覆盖后写入”。

脚本每一步的计算时间上限是 10 秒，等待人填写和等待运行不计时。

## 按钮上的绑定

绑定写在按钮的 `on.click`，由属性面板维护。用脚本或模板生成按钮时使用下面的格式。

```json
{
  "kind": "wish",
  "wish_id": "run-selected",
  "ui": {
    "blocks": { "list": { "cell_id": "todo-table" } },
    "dialogs": { "ask": { "cell_id": "ask-card" } },
    "backends": { "run": { "wish_id": "macro-run" } },
    "samples": { "task": { "entity_id": "task-sample" } },
    "tables": { "ops": { "entity_id": "operations" } },
    "config": { "agent": "codex" }
  }
}
```

多个按钮可以共用一个宏，各自绑定不同的 Block 和预设。打开宏的「代码」页会列出使用它的按钮，「另存副本」只改其中几个。

复制按钮所在的画布时，指向画布内部的绑定跟着换成副本里的对象，指向外部的保持不变。宏不会复制，仍是同一个。画布内容文件夹里的表可以在属性中设置复制时「各有一份」「各有一份，从空的开始」或「共用这一份」（`payload.data_ownership` 为 `own`、`fresh`、`shared`）。复制到另一个工作区时，后台宏需要那边的主人重新授权和发布。

## 用自己的控件当弹窗

默认的弹窗是标准表单。需要别的外观时写一个 HTML 控件，放到画布上，在按钮属性的「弹出」里为这个窗口选择它。控件处理 `dialog` 请求并返回字段的值，返回 `null` 表示取消。

```js
aiws.on('dialog', (ask) => {
  // ask: { name, title, fields, values, choices, errors }
  document.getElementById('what').textContent = ask.values.todo?.title ?? ask.title
  return new Promise((resolve) => {
    document.getElementById('full').onclick = () => resolve({ hint: '完整检查' })
    document.getElementById('cancel').onclick = () => resolve(null)
  })
})
aiws.ready()
```

宿主按 `contract` 核对返回值，不符合时带着 `errors` 再问一次。只读字段和没有候选的记录始终以脚本传入的为准。有候选的 `record` 字段返回所选记录的 `record_id`。作为弹窗运行的是单独的一份实例，只能收集输入，不能写数据、启动宏或打开其他窗口。

## 让控件提供一个值

HTML 控件在 `component.json` 用 `outputs` 声明输出（`manifest_version` 5 起，最多 16 个）。

```json
"outputs": {
  "level": { "type": "number", "title": "强度" },
  "mode": { "type": "text", "from": "config.mode" }
}
```

类型为 `text`、`number`、`boolean`、`record` 或 `json`。控件用 `aiws.on('output', (ask) => …)` 按 `ask.name` 返回当前值。`from` 指向实例的一项属性，控件没有运行时从那里读取。没有写 `from` 的值只在控件显示出来时可读。

## 在多台机器中选一台

后台宏声明一个 `runtime` 类型的参数，再把它交给 `aiws.exec`。

```js
aiws.declare({
  inputs: {},
  commands: ['make'],
  params: { runtime: { type: 'runtime', title: '在哪里运行', os: 'windows' } },
})
const r = await aiws.exec('make', ['test'], { runtime: aiws.request.params.runtime })
```

候选是执行的 Agent 名下的机器，运行窗口按名称和系统显示。`os` 为 `linux`、`macos` 或 `windows`，只留下这种系统的机器，可以省略。没有选时用 Agent 的默认机器，只有一台时自动选中。值是机器编号，可以存进表里，下次用 `from: 'task.<字段名>'` 从选中的记录里取，再加 `editable: true` 就允许改。

前端宏通常不用问机器。`ui.callBackend` 打开运行窗口后，缺的参数由运行者在那里选。

不声明这个参数时，`aiws.exec` 也用 Agent 的默认机器。选定的机器不可用时直接报错，不会换到另一台。

## 权限和旧版本

- 点击者需要能读取绑定的 Block 和它的数据，并对后台宏有运行权限。缺少权限时在按钮旁说明原因。
- 前端宏在没有网络的沙箱里运行，只能通过上面的接口访问工作区。它无需发布。
- 前端宏的 `api_version` 是 5。旧版系统不认识它，会显示“需要编码”并停用按钮，不会当成普通宏执行。升级系统后按钮恢复可用。

## 对应实现

- `src/frame/aiworkspace/core/src/uimacro.rs`：`contract`、按钮绑定和控件输出的格式
- `src/frame/aiworkspace/core/src/commands.rs`、`src/frame/aiworkspace/server/src/wish/macros.rs`：后台宏的参数、可选的机器、发布和步骤
- `src/frame/desktop/src/app/aiworkspace/ui/uimacro/`：沙箱、读取、弹窗、写入和启动
- `src/frame/desktop/src/app/aiworkspace/ui/canvas/clipboard.ts`、`surfaceOps.ts`：复制时重新指向绑定
- `src/frame/aiworkspace/examples/ui-macros/`：可以直接复制的例子
- `src/frame/desktop/tests/aiworkspace/ui-macros.spec.ts`、`ui-pages.spec.ts`：用例

## 深入阅读

- [AiWorkspace 扩展](app-aiws-extension.md)
- [开发工作区模板](app-aiws-template.md)
- [AiWorkspace](../../doc/zh_CN/aiworkspace.md)
