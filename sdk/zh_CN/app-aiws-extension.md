# AiWorkspace 扩展

AiWorkspace（AI 工作区，代码里简称 aiws）是人和 Agent 一起编辑的结构化工作区：一个工作区里有画布（工作区里的一页）、表格、富文本等数据，画布上摆着各种控件（工作区里可以安装、组合的界面元素）。AiWorkspace 扩展就是你自己写的控件。这篇写给要给 AiWorkspace 写控件的开发者，读完你会知道：三种控件分别是什么、源码目录怎么组织、怎么在自己的工作区里构建和调试、怎么导出打包给别人用，以及怎么把画布做成模板。

AiWorkspace 本身的设计见 [AiWorkspace](../../doc/zh_CN/aiworkspace.md)。

## 控件扩展是什么

一个扩展控件分两部分：

- 定义：控件的实现，由一个源码目录构建而来，保存在工作区里。定义里带着这次构建的源码快照。
- 实例：画布上的一个 Block，引用某个定义，只保存它自己的覆盖项：属性（`config`）、绑定的数据（`bindings`）和事件处理（`on`）。

改了源码重新构建，所有引用这个定义的实例立刻按新实现显示，实例自己的属性、绑定和位置不变。

扩展控件不是服务：安装控件包不会创建应用实例、不会启动任何进程。HTML 控件的代码在打开工作区的人的浏览器里运行；控件要写数据时，通过宿主提供的接口写，权限检查、冲突处理和撤销都由宿主负责。

每个控件有一个身份 `<author_did>#<name>`，例如 `did:bns:alice#hello-kpi`。`name` 是 `[a-z0-9][a-z0-9._-]{0,63}`，整个身份最长 128 字节。`author_did` 只是标签，系统不验证它；真要证明作者是谁，靠控件包的签名。别人拉取、修改、重新构建你的控件，身份里的作者仍然是你。

从写到复用的整体流程：

```mermaid
flowchart LR
  S["源码目录"] -->|aiws build| D["工作区里的定义"]
  D -->|插入| I["画布上的实例"]
  D -->|ext-export| P[".pikg 控件包"]
  P -->|安装| L["用户的控件库"]
  D -->|ext-export --install| L
  L -->|ext-import| D2["其他工作区里的定义"]
```

## 三种控件

| 种类 | 实现 | 运行什么 | 适合 |
| --- | --- | --- | --- |
| 声明式（`declarative`） | 一个 JSON 文件，列出要显示的条目 | 不运行代码，宿主解释 | 指标卡、统计条、简单列表 |
| HTML（`html`） | HTML、CSS、JavaScript | 在查看者浏览器的 iframe 里运行，通过宿主对象 `aiws` 读写数据；要受信任才自动运行 | 自定义的交互和展示 |
| 组合（`composite`） | 一个布局描述：槽位、外框、事件 | 不运行代码；子元素是画布上真实的 Block | 把多个 Block 排成一个面板 |

能用声明式就用声明式：不运行代码，不需要信任。需要自定义交互时用 HTML。需要把别的控件或富文本排在一个框里时用组合。

## 示例

仓库里有两组示例，建议边读边对照：

- `src/frame/aiworkspace/examples/hello-controls/`：一个完整的控件包。场景是一张任务表 `tasks`（字段 `title`、`status`、`hours`、`owner`）：
  - `controls/hello-kpi/`：声明式，显示任务数、工时合计、按状态的分布；
  - `controls/hello-card/`：HTML，把一条任务显示成卡片，点“Done”把状态改成 `done` 并发出事件 `completed`，带一个图片资源；
  - `controls/hello-board/`：组合，带标题的面板，里面一列 `hello-card`，依赖 `hello-card`，把卡片的 `completed` 冒泡成自己的 `card_done`；
  - `templates/team-board.template.json`：模板条目的样子；
  - `aiws-manifest.json`：包清单。
- `src/frame/aiworkspace/examples/control-examples/`：四个用到较新能力的控件：电视屏（`tv-screen`，按服务时钟同步播放的媒体槽）、限时可见（`time-limited`，槽位在首次打开后一段时间内可见）、照片投票（`photo-vote`，投影、放置时选择或创建数据表、初始化动作）、一起听（`listen-together`，HTML 控件自己决定绑定、动作转发、个人状态）。

## 源码目录

一个控件是一个目录，以 `hello-card` 为例：

```
hello-card/
├── component.json    接口：身份、种类、属性、绑定、事件、入口文件
├── view.html         入口（HTML 控件）
├── style.css
├── behavior.js
├── check.svg         资源
├── AGENT.md          给 Agent 看的自述
└── .aiws-build.json  客户端私有：上次构建或拉取的基线
```

规则：

- 最多 64 个文件，可以有子目录，文件名就是相对路径（如 `icons/check.svg`）。
- 以 `.` 开头的文件和目录是客户端私有的，不进快照。
- 目录里的每个文件都进源码快照，不管 `component.json` 有没有提到；`component.json` 提到但不存在的文件会让构建失败。

### component.json

| 键 | 说明 |
| --- | --- |
| `manifest_version` | 必填，`1` 到 `7`，见下文 |
| `ident` | 必填，`{ "author_did", "name" }` |
| `kind` | 必填，`declarative`、`html` 或 `composite` |
| `title`、`description` | 标题（必填，最多 256 字符）、说明（最多 4000 字符） |
| `host_api` | HTML 控件写给哪个版本的宿主接口，默认 2，最高 8 |
| `accepts`、`allow_no_source`、`default_size` | 主数据源可以是什么类型、是否允许没有数据源、默认尺寸 `{ w, h }`。组合控件没有前两项 |
| `config_schema` | 实例属性，JSON Schema 的子集：`type`、`enum`、`default`、`required`、`title`、`description`、`minimum`、`maximum`、`minLength`、`maxLength`，以及嵌套用的 `properties`、`items`。用了其他关键字构建会失败。Desktop 按它生成实例的属性表单 |
| `bindings` | 命名的数据输入：`{ "<名字>": { "accepts", "required", "title", "description" } }`，名字是 `[a-z][a-z0-9_]{0,31}`，最多 32 个 |
| `events` | 控件对外发出的事件（见“事件和动作”） |
| `actions` | 实例工具栏上的动作，最多 16 个 |
| `entry` | 入口：声明式是一个 JSON 文件名；HTML 是 `{ "html", "css", "js" }`；组合是 `composition.json` |
| `assets` | 随源码带的资源文件，进快照和包，但不内联进定义 |
| `catalog` | 在插入目录里怎么显示：`{ "group", "icon", "description" }` |
| `agent` | 给 Agent 的 Markdown 自述文件名，最大 64 KiB |
| `deps` | 依赖的其他控件身份，最多 32 个 |
| `outputs` | HTML 控件提供给前端宏读取的值，最多 16 个，见[前端宏](app-aiws-ui-macros.md#让控件提供一个值) |

入口文件、`AGENT.md` 会内联进定义，整个定义不超过 512 KiB。

`manifest_version` 是这个文件格式的版本，新版本只增加可选的键。用到哪项能力，就至少写到那个版本，否则构建会提示你升高版本号：

| 版本 | 增加的能力 |
| --- | --- |
| 1 | 声明式和 HTML 控件 |
| 2 | 组合控件、`deps` |
| 3 | `events`、HTML `host_api: 3`、声明式的按钮、组合控件的事件和 `grid` 布局 |
| 4 | `actions`、HTML `host_api: 4`、组合控件的投影、媒体槽、限时可见 |
| 5 | `on_bind`、`on_init_control`（放置时绑定什么、放好后做什么）、`outputs`、HTML `host_api: 5` 至 `8` |
| 6 | 包清单里模板的 `category`；`component.json` 没有新增 |
| 7 | 包清单里模板的 `data`（场景模板要的数据，见“模板”）和模板带的 schema 文档；`component.json` 没有新增 |

## 声明式控件

入口是一个 JSON 文件，例如 `hello-kpi` 的 `declarative.json`：

```json
{ "layout": "stack", "items": [
  { "kind": "metric", "label": "Tasks", "bind": "tasks.count" },
  { "kind": "value",  "label": "Hours", "bind": "tasks.sum:hours" },
  { "kind": "bar",    "label": "By status", "bind": "tasks.status" } ] }
```

- `layout`：`stack`（纵向）或 `row`（横向）。
- 条目种类：`text`、`value`、`metric`、`bar`、`list`、`badge`、`button`（`manifest_version` 3 起，`{ "kind": "button", "label", "emit", "params" }` 发出一个事件）。
- `bind` 表达式：前缀是 `bindings` 里声明的名字，后面是 `count`（行数）、`sum:<字段>`、`avg:<字段>`、`min:<字段>`、`max:<字段>`，或一个字段名；`props.<键>` 读一条记录的属性。`bar` 按字段分组计数，`list` 可以用 `limit` 限制条数。
- `format`：`text`、`number`、`percent`、`currency`。
- `view.items`：查看模式下改用的另一组条目。
- `inspector`：属性面板里的可编辑项，种类有 `text`、`number`、`select`、`boolean`、`color`。

宿主解释这些条目，不执行任何代码。

## HTML 控件

`component.json` 里写 `kind: "html"`、`host_api` 和 `entry: { "html", "css", "js" }`。控件在查看者浏览器的 iframe 里运行，只跟宿主对象 `aiws` 打交道。`hello-card` 的 `behavior.js` 里用到的基本写法：

```js
aiws.input('task').props().then(render)                            // 读绑定的记录
aiws.watch('task', () => aiws.input('task').props().then(render))  // 数据变化时跟着更新
done.onclick = () => aiws.record('task').set({ status: 'done' })   // 写数据经过宿主
aiws.ready()                                                       // 告诉宿主已经准备好
```

宿主等待 `aiws.ready()` 最多 8 秒；每次调用宿主接口最多等 20 秒。

### 宿主接口

宿主同时支持 2 到 8 的所有版本，控件按自己声明的 `host_api` 使用：

| 版本 | 增加的成员 |
| --- | --- |
| 2 | `aiws.bindings`、`aiws.input(name)`（读行、字段、Markdown、属性、字节）、`aiws.watch`、`aiws.table(name).upsert` / `setColumn`、`aiws.record(name).set`、`aiws.text(name).setMarkdown`、`aiws.createBlock`、`aiws.batch`、`aiws.asset(name)`、`aiws.context.config`、`aiws.notify`、`aiws.ready` |
| 3 | `aiws.emit(name, params)`、`aiws.context.interactive`（是否运行态）、`aiws.createBlock` 的 `parent` / `slot` |
| 4 | `aiws.onConfig`、`aiws.serverNow()`（服务时钟）、`aiws.userState.get` / `set`（每个人自己的状态）、`aiws.mediaUrl`（可拖动播放的音视频地址）、`aiws.on('action:<id>')` |
| 5 | `aiws.on('bind')`、`aiws.on('init_control')`：放置控件时由脚本决定绑定 |
| 6 | `aiws.query(sql, params)`：对工作区的表做一次 SQL 查询 |
| 7 | `aiws.mediaUrl` 和 `input(name).bytes` 可以要缩略图或内嵌用的派生版本，而不是原始文件 |
| 8 | `aiws.params`、`input(name).records(options?)` / `listing(options)` / `sibling` / `thumbnail`、`groups`、`openPermissions`、`openCommandGrants`、`openNote`、`on("record")`、`openVisit`、`addPhotos`、`addComment`、`previewFiles`、上下文动作、`page` / `openPage`、`expand`、`confirm`、`copy` 和 `chooseCover`，手机可选的 `outline.set` / `outline.clear` 和 `mapPresentation`，手机与桌面可选的 `placeDetail` |

宿主比定义旧时（定义的 `host_api` 高于宿主支持的版本），控件显示为静态快照并提示“需要宿主 API n”，不会报错。使用可选成员时先判断它是否存在，例如 `typeof aiws.asset === 'function'`。

### 在活动议程中切换场次

在 `component.json` 写 `manifest_version: 7` 和 `host_api: 8`。WebSDK 导出 `AIWS_HTML_API_VERSION`、`AiwsSurfaceParameter`、`AiwsSurfaceParams` 和 `AiwsHtmlHostV8`。假设画布 `agenda` 的 `config.params` 如下。

```json
{
  "embedded": true,
  "definitions": [
    { "id": "session", "type": "number", "options": [1, 2], "default": 1, "expose": true }
  ]
}
```

`embedded` 隐藏默认参数条。只有 `expose:true` 的参数向本页扩展开放。给表格块 `agenda-view` 写入 `filter:{"op":"cmp","field_id":"slot","operator":"eq","value":{"$param":"session"}}`。将地图的 `bindings.stops` 和控件的 `bindings.sessions` 都设为 `{"entity_id":"events","selector":{"kind":"table_view","cell_id":"agenda-view"}}`。地图还需绑定地点表，并在 `config.stop_fields` 中把 `title/date/place/order` 指向实际列，可在 `period_hours` 里把时段选项 ID 映射到小时。

下面的 `behavior.js` 绑定扩展自己的数字下拉框、还原按钮和计数输出。`watch` 回调只发变更通知，异步取数时要处理迟到的旧结果。

```js
const picker = document.querySelector("select")
let revision = 0
async function render() {
  const pending = ++revision
  const values = await aiws.params.get()
  const rows = await aiws.input("sessions").records()
  if (pending !== revision) return
  picker.value = String(values.session)
  document.querySelector("output").textContent = String(rows.length)
}
picker.onchange = () => aiws.params.set({ session: Number(picker.value) })
document.querySelector("button").onclick = () => aiws.params.reset(["session"])
aiws.params.watch(render)
aiws.watch("sessions", render)
aiws.ready()
render()
```

`records()` 保留记录 ID、版本和按字段 ID 索引的值。`set` 只更新传入项，`reset()` 还原所有开放项。个人选择存在 `surface:<id>/params`，`?id=agenda&p.session=2` 只影响当前窗口。改共享默认值及其他画布配置通常需要 `structure`，背景和纸张大小沿用 `update`。修改 Cell 或容器的 `bindings`、`on`、`def_ref` 也需要 `structure`。根配置需要 `manage`。

参数声明的字符串 `all_value` 表示跳过条件，`empty_value` 让等值条件匹配空字段。`and` 或 `or` 条件组可写 `when:{"$param":"team"}`，参数未设或取全部时跳过整组。若 `venue` 引用会场表，条件 `{"op":"cmp","field_id":"venue","operator":"in","value":{"$param":"tag","lookup_tokens":"labels"}}` 在可读会场的 `labels` 列中精确匹配标签。权限始终按实际查看者计算。声明失效或类型错误时先修正声明。

### 自定义手机画布大纲

`aiws.outline(target?, depth?)` 仍可读取工作区目录。受信的 API 8 控件在手机画布上交互运行时，可用 `aiws.outline.set({title, nodes}, onActivate)` 接管左上角的目录。先探测成员是否存在，较早的宿主和桌面仍需保留控件自己的筛选入口。上例的 `render()` 取得最新的 `values` 后，可以加入以下代码。

```js
if (aiws.outline?.set) {
  await aiws.outline.set({
    title: "场次",
    nodes: [1, 2].map(n => ({
      id: String(n), title: "第 " + n + " 场", selected: values.session === n
    }))
  }, id => aiws.params.set({ session: Number(id) }))
  picker.hidden = true
}
```

每个节点有全树唯一且稳定的字符串 `id` 和非空 `title`，可带 `subtitle`、`color`（`#RRGGBB`）、`badge`（数字或短日期字符串）、`icon`（`route` 或 `calendar`）、`selected` 和 `children`。点箭头只展开或折叠。点行关闭抽屉，回调收到节点 ID，宿主保留当前全屏目标。用同一方法更新树和回调。调用 `await aiws.outline.clear()`、卸载当前实例、撤去读取权限或切换画布后还原默认目录。大纲只存在于当前窗口，不写入工作区。

需要并列视图时，在同一次注册中增加 `tabs`。顶层 `title` 和 `nodes` 构成第一个标签页，其他标签页分别提供唯一的 `id`、`title`、`nodes` 和可选的空态文字 `empty`。节点 ID 在所有标签页中唯一，激活时共用同一个回调。给节点设置 `lines` 可显示固定四行高的卡片，第一行显示标题，下面最多显示三行文字。切换标签不触发节点回调。

标签页的 `filters` 可声明多组单选条件，每组的 `title` 是不限条件时的文字。第一组显示为按钮，后续组显示为下拉框。节点的 `tags` 需要包含每个已选项的 ID，各组应使用不同的前缀。筛选仅保留在当前画布的内存中，不修改个人参数。

节点指定 `image` 时，卡片默认显示整幅缩略图、标题和一行说明。设置 `layout: "media"` 后，缩略图在左，右侧依次显示标题、`lines` 中的前三项、`subtitle` 和自动换行的标签。`labels` 是显示用的字符串数组，筛选仍使用 `tags` 中的选项 ID。

图片取自当前工作区可读的完整绑定，可用 `{binding, record, field}` 指向表中用途为 `image` 的引用字段，或用 `{binding, member}` 指向目录图片。不可直接传入网址。缺图显示插画。`disabled: true` 可保留暂时无法跳转的条目。

`marks` 在图片左上角显示带颜色的短标签。`media` 卡片还可用 `badges` 在图片左下角显示最多两个标识。每个标识都要提供 `label` 供读屏使用。`icon` 可选用 `sight`、`food`、`transport`、`lodging`、`shop`、`branch` 或 `bookmark`。省略或无法识别图标时显示 `label` 文字。

```js
await aiws.outline.set({
  title: "行程大纲",
  nodes: [{ id: "all", title: "全程" }],
  tabs: [{
    id: "places", title: "地点列表", empty: "暂无地点",
    filters: [
      { title: "全部", options: [{ id: "status-planned", title: "行程中" }, { id: "status-unplanned", title: "候选" }] },
      { title: "全部分类", options: [{ id: "category-sight", title: "景点" }, { id: "tag-赏樱", title: "#赏樱" }] }
    ],
    nodes: [{
      id: "place-park", title: "公园", layout: "media", lines: ["滨河路南门"], labels: ["#赏樱"],
      tags: ["status-planned", "category-sight", "tag-赏樱"],
      image: { binding: "places", record: "park", field: "cover" },
      marks: [{ label: "D1-1", color: "#eb8a39" }],
      badges: [{ label: "景点", icon: "sight" }]
    }]
  }]
}, onActivate)
```

### 联动 HTML 行程和地图

Team Trip 的 [PlanController](../../src/tools/buckyos-agent/aiws-packages/team-trip/src/PlanController.js) 把 `overview-table` 的 `source_ref` 和 `bindings.stops` 都指向 `plan`。HTML 通过 `aiws.input("stops").records({dateField:"date"})` 取得树序记录，按个人参数筛选。地图的 `bindings.stops` 直接查询同一张表。下面的例子仅保留地图联动所需的配置。

```json
{
  "bindings": {
    "places": [{ "entity_id": "places" }],
    "stops": {
      "entity_id": "plan",
      "selector": { "kind": "table_query", "tree": true, "sorts": [{ "field_id": "date", "direction": "asc" }] }
    }
  },
  "config": {
    "list": { "entity_id": "overview-table" },
    "stop_fields": { "title": "title", "date": "date", "place": "place", "view_order": true }
  }
}
```

地图的 `config.list` 指向同一画布中以该表为来源的 HTML 实例。地图将列表的 `config.filter_presets` 与 `selector.filter` 取交集，并复用列表的照片和足迹绑定。列表脚本需自行应用相同条件，跳过仅作上下文的祖先行。完整示例见 [overview.ts](../../src/tools/buckyos-agent/aiws-packages/team-trip/src/overview.ts)。使用 `table_view` 时，地图仍跟随 `cell_id` 指定的表格块。

点手机行程地图上的站号打开详情。点详情中的行程记录，或通过 `open` 将记录定位到 HTML 实例时，宿主发送 `record` 事件。请在 `aiws.ready()` 前注册 `aiws.on("record", ({record, occurrence, nonce}) => reveal(record))`。`record` 是记录 ID，`occurrence` 是重复事件的原始开始时间或 `null`，`nonce` 是本次请求的序号。数据尚未到达时先记住 ID，渲染后再展开父项并滚动到目标。

手机全屏地图可设置 `config.phone_overview: true` 和 `config.phone_presenter: {"entity_id":"trip-bar"}`，指定同一画布上可提供展示状态的 HTML 实例。该实例可在检测到 `aiws.mapPresentation` 时调用 `await aiws.mapPresentation(mapId, state, onAction)`。每次更新传入完整的 `state`，传 `null` 可清除。地图和大纲的注册分别随实例失效。

- `state.colors` 把日键映射到 `#RRGGBB`。有相对日序时使用 `D0`、`D1` 等，否则沿用日期。未安排使用 `none`。
- `records` 是当前范围可见的记录 ID 数组，供快捷操作筛选。`focus: {record, number}` 让地图区分同一记录的多个端点，`number` 是全程唯一的内部到访序号。地图、列表和大纲的可见站号每天从 1 开始，子活动不占号。
- 从地点卡跳转时，先传入 `focus: {place: recordId}`，再发出指向该地图、设置了 `reveal: true` 且不带行程记录的 `open` 事件。宿主从地图绑定的第一个地点来源读取该记录，居中显示并保留当前缩放和筛选，不弹出详情。没有坐标时视野不变。
- `travel: true` 且可定位 `current` 指定的记录时，地图显示当前站和进度。手机地图的「当前位置」按钮只定位设备，不更改 `current`，也不触发 `onAction`。`currentLabel`、`setLabel` 和 `clearLabel` 分别提供标记和操作文字。仅在本人可操作时传对应按钮文字。点按钮触发 `onAction(recordId, "set" | "clear")`，由模板核对权限并提交。

在普通 HTML 实例的运行态，可使用下面的接口。绑定应指向本工作区内可读的完整实体。打开面板、预览和上传需要用户操作。

- `aiws.openVisit(recordId)` 打开打卡面板，`aiws.openVisit()` 打开我的足迹。实例以活动表为 `source_ref`，将 `footprints` 绑定到 `buckyos.footprint@1` 表，并分别开启 `config.item_fields.checkin` 和 `mine`。足迹表的 `item` 字段应引用该活动表。打卡需要足迹表的 `append` 权限和本人确认。
- `aiws.addPhotos(recordId, placeId?)` 让用户选文件，加入 `photos` 目录的上传队列并关联该活动。需要目录的 `append` 权限。绑定 `places` 且能确定起点时默认关联起点。指定 `placeId` 时，只能选该活动在绑定表中的起点或终点。
- `aiws.addComment(binding, recordId)` 在用户点按后打开宿主的评论编辑框，用户保存后才写入。参数 `binding` 是本地可读整表的绑定名或 `"source"`。当前画布内容文件夹需要 `comment` 权限。可用 `aiws.context.canComment` 判断是否显示入口。
- `await aiws.input("photos").thumbnail(name, 140, 140)` 返回目录成员的缩略图数据 URL，无缩略图时返回 `null`。`aiws.previewFiles(dirId, names, start)` 在宿主中预览文件，`start` 是 `names` 中的一个文件名。目录需直接绑定，或由来源表的 `object_ref` 字段引用。

### 用数据决定画布上显示哪些块

在 Surface 的 `config.visible_when_populated` 中列出规则。每条规则含 `sources` 和 `blocks` 两个本地引用数组。来源中任一表有可读记录时显示对应块，全部为空时这些块不占用自由画布的初始缩放范围和手机浮动入口。没有规则的块始终保留。规则控制展示，实际访问权限仍由数据源和块的 ACL 决定。自由画布可以用 `config.html_slots` 调整 HTML 同时运行数量，默认 4，范围 4 到 12。标准表格块设 `config.zoom_preview` 为 `"table"` 后，在缩小画布比较方案时保留表格内容。尺寸小到只能显示占位符时，仍使用占位符。

### 从标准表定位地点并维护多个选点集合

给表格块设置 `config.focus_target`，指向同一画布、绑定本表且可读的地图。点一条记录时按来源表和记录 ID 定位，标题相同也能分别查看。只绑定地点的地图可以设置以下 `config.selection_list`。示例中的集合表为每个方案保存一个 JSON 数组，数组成员是地点的记录 ID。

```json
{
  "selection_list": {
    "source": { "entity_id": "shortlists" },
    "field": "places",
    "param": "selection",
    "preview": "preview_point",
    "description": "note",
    "title": "加入列表",
    "empty": "只添加地点"
  }
}
```

在画布 `config.params.definitions` 声明两个可公开的文本参数。将 `selection` 设为某条集合记录的 ID 会高亮对应图钉，空值默认使用第一条。将 `preview_point` 设为形如 `"35.1,135.7"` 的纬度和经度显示临时点，清空参数即可取消。右键新增时，`description` 指定简介写入哪个字段。若同时选择集合，宿主把新增地点和更新集合放在同一提交里，并检查集合字段的修订号。

### 扩展地图地点详情

第 9 版 Map 契约中，`bindings.places` 绑定一张或多张 `buckyos.place@1` 表。点标记即可查看地点、导航、分享记录链接和讨论。附近多个地点按“表 ID、记录 ID”去重，标题页签切换地点。展开后 Overview 默认读取 `note` 和 `url`。照片目录绑定独立于活动表，`bindings.photos` 接受一个 `buckyos.dir` 引用。

下面的巡检地图指定同一画布上的可信 HTML 实例 `inspector` 补充详情。实例通过 `bindings.sites` 直接绑定同一张 `stations` 表。地点表中 `ext` 是 JSON 字段，示例从中读取 `owner` 和 `job`。配置详情时，各项均可省略。

```json
{
  "kind": "map",
  "layout": { "mode": "data" },
  "bindings": { "places": [{ "entity_id": "stations" }] },
  "config": {
    "place_detail": {
      "presenter": { "entity_id": "inspector" },
      "actions": ["report"],
      "overview": { "description": "note", "links": ["url"] }
    }
  }
}
```

在实例的 `behavior.js` 中检测可选接口。示例地图的实体 ID 为 `site-map`。用户点“上报”时，这个示例只显示目标 ID。实际提交要在回调中重新检查权限、目标记录和版本。

```js
async function describe({ place }) {
  const rows = await aiws.input("sites").records()
  const site = rows.find(r => r.record_id === place.selector.record_id)
  if (!site) return {}
  const { title, ext } = site.values
  return {
    titleLines: ext?.owner ? ["负责人 · " + ext.owner] : [],
    actions: [{ id: "report", icon: "clipboard", label: "上报",
      targets: [{ label: title, record: place }] }],
    tabs: ext?.job ? [{ id: "log", title: "巡检记录", rows: [{ title: ext.job }] }] : []
  }
}
if (aiws.placeDetail) {
  aiws.placeDetail("site-map", describe, ({ action, target }) => {
    if (action === "report") aiws.notify("上报地点 " + target.selector.record_id)
  }).catch(error => aiws.notify(String(error)))
}
aiws.ready()
```

`await aiws.placeDetail(mapId, render, onAction)` 注册或替换展示函数和动作回调，`await aiws.placeDetail(mapId, null)` 取消。手机和桌面均支持交互运行中的可信实例，地图无需全屏。已有的 `aiws.mapPresentation` 仍可负责手机地图定位和进度。旧宿主或旧工作区可保留原有操作。

宿主在打开、切换地点和绑定数据变化时请求 `render({mapId, place, records, routes, focus, number, canCommit})`。地点 `place`、可见到访 `records` 的每一项、到达路段 `routes` 的每一项及可选的聚焦记录 `focus` 都是 `{entity_id,selector:{kind:"table_record",record_id}}`。`number` 可区分多次到访。`canCommit` 表示当前模式和实例权限是否允许提交，扩展仍需检查目标表的写入权限与记录版本。实例要直接绑定可读的完整地点表，访问到访、目录和足迹时也要直接绑定对应实体。切换地点、关闭详情、撤权或卸载后，旧请求和回调失效。单次展示请求超时 4 秒后，内置详情仍可用。

| 返回项 | 取值与约束 |
| --- | --- |
| `titleLines`、`badge` | 最多四行附加文字和 `{text,color}` 短编号，颜色为 `#RRGGBB` |
| `cornerImage` | `{field,angle?}` 从 `place_detail.images` 允许的地点图片字段取图。`{stamp:true,angle?}` 由宿主从已绑定的标准足迹中核验并读取本人最近可读成品章。旋转范围为 −45 至 45 度 |
| `actions` | 每项有 `id`、`label`、`icon`，可选 `order`、`disabled`、`targets`。ID 必须列在 `place_detail.actions`。图标支持 `flag`、`flag-off`、`clipboard`、`check`、`star`、`plus`、`send`。内置导航、打开地图、分享的顺序值分别为 0、10、20，扩展默认为 30 |
| `targets` | 非空数组，每项为 `{label,record}`，记录限于当前地点或其可见到访。单目标直接执行，多目标先选择。用户操作后宿主调用 `onAction({mapId,place,action,target})`，无目标时省略 `target` |
| `photos`、`onMore` | 补充同一照片目录里的成员名数组，明确的地点关联优先。设置 `onMore:true` 时，宿主用 `place_detail.album:{page:{entity_id},cell:{entity_id}}` 指向的可读目录块临时按地点筛选 |
| `tabs` | 追加到 Overview 后，页签是 `{id,title,rows}`，保留 ID `overview`。行需提供 `title`，可含 `subtitle`、`time`、`active`、`record` 和 `route`。路线引用必须来自当前 `routes` |

`place_detail.cover` 可指定封面字段，默认使用 `cover`。`overview.description` 是文本字段 ID，`overview.attachments` 是附件引用字段 ID 数组，`overview.links` 是 HTTP(S) 链接文本字段 ID 数组。宿主按访问权限读取文件、预览或提供下载。数据只作为文字或声明的媒体引用显示，不能传入 HTML。

### 由已导入的控件创建场次页

控件在用户点击后调用下列函数。`openPage(seed)` 找到匹配的画布时打开并返回 `true`，未找到时返回 `false`。`context.create` 表示能否在 `surfaces` 下建页。`page(spec, false)` 只建页，省略第二个参数会同时打开。成员使用工作区已经导入的控件，无需各自安装包。

```js
async function openSession(number) {
  const seed = "session-" + number
  if (await aiws.openPage(seed)) return
  if (!aiws.context.create || !await aiws.confirm("创建第 " + number + " 场议程？")) return
  await aiws.page({
    seed,
    title: "第 " + number + " 场",
    layout: "flow",
    blocks: [{
      id: "schedule",
      payload: {
        view: { type: "table" },
        source_ref: { entity_id: aiws.bindings.sessions.entity_id },
        filter: { op: "cmp", field_id: "slot", operator: "eq", value: number }
      }
    }]
  })
}
```

`seed` 长 1–56 个字符，使用 ASCII 小写字母、数字、下划线和连字符，以字母或数字开头。所有派生 ID 也要遵守这个规则，最长 64 个字符。画布使用 `seed` 作 ID，内容目录是 `<seed>-content`，1–512 个 Cell 各用 `<seed>-<id>`。`layout` 可选 `flow` 或 `free`，还可以传画布 `config` 和每个块的 `placement`。`source_ref` 和 `bindings` 使用调用实例原有绑定允许的可读来源。HTML 子块继承当前定义、绑定和事件。富文本块的 `text` 创建独立正文，ID 为 `<seed>-<id>-d`。所有创建操作同一次提交，服务逐项检查权限。重试时核对画布、内容目录、种子和控件定义。标识冲突时停止，已创建的页面保留人工修改。

新建需要在线，已导入的页面可以在本地重开。宿主把 `aiws.page(spec)` 转成 `ext.add_from_template` 请求 `{workspace_id,instance_id,parent_id:"surfaces",id_seed,page:spec}`。`instance_id` 是当前 HTML 实例的 ID，`id_seed` 必须等于 `page.seed`。服务核对页面和子块的来源，复用模板建页、引用重映射和去重逻辑。RPC 沿用加页响应，`aiws.page` 返回画布 ID。

对声明了树的表，`aiws.input(name).records({dateField:"day"})` 按日期和树序读取完整记录。用 `await aiws.input(name).sibling(recordId,"before","day")` 取得同级插入值，复核相邻行后再用 `aiws.submit(operations,label,preconditions)` 提交。上下文动作只允许对绑定的表做受限操作，不能追加前置条件。

`aiws.context.principal` 是登录主体，`aiws.context.did` 可能为空。`await aiws.groups()` 返回当前调用者可见的组和 `complete`。每组带 `group_id`、`title`、本人是否属于该组的 `member` 和可读的 `members`。名单为 `null` 时保留未知状态。通过 `aiws.openPermissions()` 打开设置。

新版 Desktop 在 `aiws.context.owner` 标明当前用户是否为工作区主人。检测到 `aiws.openCommandGrants` 后，在线的主人可在交互式控件的点击事件中调用 `await aiws.openCommandGrants(repos)` 打开宿主的“系统命令与资源”。可选的 `repos` 是最多 50 个 `owner/repo` 字符串，用于建议仓库范围。控件无法指定执行身份、勾选权限或读取设备绑定。调用返回只表示已打开窗口，授权和发布均由主人在宿主里确认。

控件也可调用 `await aiws.openCommandGrants(repos, event)`。第二个参数为当前控件在 `on` 中直接绑定到单个 `kind: "wish"` 动作的事件名，用来只处理这个宏。

- 已发布、由主人运行、草稿命令均已绑定 GitHub 或开发设备的宏，窗口列出各资源缺少的仓库和共用这些资源的宏。
- 使用 `external.run`、`file.copy` 等命令的宏没有仓库的概念。窗口只列出这个宏申请的命令，由主人填写程序、账号和目录。
- 其他尚未授权的宏走常规设置流程。向导处理不了的宏会列在“这些宏需要逐条授权”里。

主人保存后进入该宏的发布确认页，其他宏须逐个核对并发布。旧版 Desktop 会忽略第二个参数，也不列出向导处理不了的宏。

使用 `aiws.watch("$notes", refresh)` 监听便签变化，重新检查读权限后再显示摘要。点开原讨论用 `aiws.openNote(entityId)`。

普通控件可用 `aiws.expand(height, width?)` 临时展开。悬浮工具栏的可选宽度以锚点所在侧为准，受安全区限制。传入高度 0 即恢复原尺寸。`aiws.copy(text, true)` 把内容复制到剪贴板并在可用时打开 Agent 面板，用户核对后再发送。`aiws.context.manage` 为真时可用 `aiws.chooseCover()` 打开封面选择框。`aiws.bindings[name].capabilities` 可用来决定显示哪些按钮，最终权限以执行时服务端检查为准。

API 8 的宿主可提供以下两个方法，调用前请先判断是否存在。

- `aiws.focusBlock(id)` 定位当前画布上可读的 Block。适合定位运行时新增的分支。
- `aiws.sendToAgent(text, requestId)` 仅供可信的交互式 HTML 控件使用，实例需声明 `config.agent_tasks: true`。调用者须有该控件的更新权限，且能使用个人 Agent。在按钮上说明将交给 Agent 的任务和范围，需要取消时让用户在点按钮前选择。每次真实按钮点击只允许发送一次。宿主补充当前工作区、控件和任务 ID，直接投递到个人 Agent 会话。投递成功后自动打开 Jarvis 对话并返回 `true`，失败时抛错。结果需要在目标表另行核对。任务 ID 使用工作区内唯一的小写记录 ID，传输重试沿用原 ID，用户主动再次生成时分配新 ID。

目录控件可用 `aiws.input("files").listing({places:"rooms",items:"sessions",item_fields:{place:"venue",title:"subject",date:"day",time:"starts",duration:"minutes",timezone:"zone"}})`。这里 `rooms` 和 `sessions` 是绑定名。调用 `dir.list` 或 `dir.query` 时使用实体 ID，可分别为自定义表传 `item_fields`、`place_fields`、`footprint_fields`。手工 `dir.link` 优先，多个候选冲突时不自动推断。

原生 `directory` 控件在手机全屏时可启用相册。将 `config` 设为 `{"layout":"photos","accept":"media","wall":true,"mode":"wall","mobile_album":{}}`，在画布的 `config.extend_to_edges` 中引用该控件。另一个入口可用 `mobile_album.wall.entity_id` 指向主控件，共用精选和个人视图。桌面、打印、固定日及回忆页继续使用原有视图。

视频有时长时返回 `duration_ms`。检查 `dir.query` 的 `truncated` 标记，截断时提示结果不完整。旧服务缺少该标记时，达到请求上限的结果可能不完整。只有 `dir.list` 返回 `photo_comments: true` 且评论父目录允许发言时，才为单张媒体创建注释。用目录引用作 `target`，用 `{"kind":"aiws/photo","object_id":"媒体对象 ID"}` 作 `range`。读取要求注释和目录同时可读，且该对象仍属于该目录。

### 资源

图片、字体、数据文件写进 `assets`，放在同一目录。运行时用 `aiws.asset(name)` 取得一个 blob URL；`name` 必须在 `assets` 里。资源随源码快照和包走，不内联进定义。

### 运行和信任

版本 8 在仅允许脚本的隔离 iframe 中运行，CSP 限制外部资源。使用宿主消息接口访问数据，在交互模式更新开放的个人参数。写入、建页和宿主对话框还需要用户先点击或按键。版本 2–7 保留原同源行为。各版本的[信任规则](../../doc/zh_CN/aiworkspace.md#权限)相同。

- 构建 HTML 控件、把它从控件库引入工作区，都需要工作区的管理（`manage`）权限，这样写进去的定义是受信任的。
- 查看者的浏览器只自动运行受信任的 HTML 控件；不受信任的，只有查看者手动启动才运行。
- 用模板加进来的 HTML 控件，包的风险等级低、或者操作的人管理这个定义时直接受信任；否则要等有管理权限的人在“工作区控件”里点“信任这个控件”。

## 组合控件

组合控件的入口是 `composition.json`，只描述布局，不运行代码。`hello-board` 的例子：

```json
{
  "layout": { "algorithm": "stack", "direction": "column", "spacing": "{{config.gap}}", "padding": 12 },
  "slots": {
    "header": { "max": 1, "accepts": ["richtext", "shape"], "placement": "top", "title": "Header" },
    "cards": { "accepts": ["cell:did:bns:alice#hello-card", "richtext"], "min": 0, "placement": "stack", "title": "Cards" }
  },
  "events": { "card_done": { "from": { "slot": "cards", "event": "completed" }, "title": "A card was completed" } },
  "chrome": { "background": "{{config.background}}", "radius": 12, "title": { "text": "{{config.title}}", "slot": "header" }, "empty": "Drop task cards here" }
}
```

- `layout`：宿主自带的算法，`stack`（方向、间距、内边距）、`fixed`（子元素保留自己的坐标）或 `grid`（`columns` 1 到 12、`gap`）。不从包里加载算法。
- `slots`：最多 16 个。`accepts` 写收什么：`cell:<身份>`（某个控件的实例）、`richtext` 这样的视图类型，或 `container`；`min` 是插入时创建几个、`max` 是上限；`placement` 是 `top`、`stack`、`bottom` 或 `free`。
- `chrome`：背景、圆角、边框、标题、空状态文字。
- 字符串里的 `{{config.<键>}}` 取实例属性，没设置就用 `config_schema` 的默认值。
- `events`：把某个槽位里子控件的事件冒泡成组合控件自己的事件。

实例是一个容器，槽位里的内容是画布上真实的 Block，可以单独选中、批注、被 Agent 寻址，各自带一个 `slot` 字段。改布局或外框后重新构建，已有面板重新排布，用户内容不会重建。

组合控件用到的其他控件写在 `component.json` 的 `deps` 里。构建时每个依赖必须已经在同一个工作区里（否则报 `DEP_MISSING`），被依赖的定义不能删除，导出时自动一起带上。

`manifest_version` 4 起，组合控件还可以有投影（`projections`：把绑定的表、目录等按模板展开成只读的显示元素）、媒体槽（`media`）和限时可见的槽位（`visible`）；`control-examples` 里有完整用法。

## 事件和动作

控件在 `component.json` 的 `events` 里声明事件（最多 16 个，参数类型有 `string`、`number`、`boolean`、`object`、`entity`）。HTML 控件用 `aiws.emit` 发出，声明式控件用 `button` 发出，组合控件冒泡子控件的事件。

实例在自己的 `on` 里给事件绑定处理（每个事件一个，或最多 4 个）：

| 处理 | 作用 |
| --- | --- |
| `{ "kind": "write", "target", "what", "args" }` | 写实例绑定的数据：`recordSet`、`upsert` 或 `setMarkdown` |
| `{ "kind": "wish", "wish_id", "inputs" }` | 运行一个许愿格（写下要求、由 Agent 执行并写回结果的格子）的下一步 |
| `{ "kind": "wish", "wish_id", "ui" }` | 启动一个[前端宏](app-aiws-ui-macros.md)，`ui` 写明它读哪些 Block、调用哪个后台宏 |
| `{ "kind": "open", "target" }` | 打开一个绑定或实体 |
| `{ "kind": "notify", "text" }` | 本地提示 |

例如，在定义的 `events` 声明 `{"focus":{"params":{"record":{"type":"string","required":true}}}}`，实例的 `on` 写入以下配置。

```json
{
  "focus": {
    "kind": "open",
    "surface": { "entity_id": "agenda" },
    "destination": { "entity_id": "agenda-view" },
    "binding": "sessions",
    "record": "{{event.record}}",
    "reveal": true
  }
}
```

点击记录后调用 `aiws.emit("focus",{record:row.record_id})`。版本 8 校验事件参数。目标必须是声明的可读画布本身或其直接子项。定位记录还要求目标使用该表，且记录属于绑定结果。`reveal` 可切换手机可见区域，`params` 可更新目标画布开放的个人参数。

在画布 `config.context_actions` 中可以为同一种动作列出数组，按来源和可选的记录 ID 取首个匹配项。也可为 `record`、`calendar` 或 `discussion` 指定 `{"instance":{"entity_id":"signup-control"},"source":{"entity_id":"events"}}`。可加 `record_id` 限定单条记录。来源匹配、可读且 HTML 实例可信时，控件从 `aiws.context.action` 读取 `kind`、`source` 和适用的 `record`、`date`、`note`。模板决定按钮和处理规则。上下文动作中 `read` 只可读取实例绑定和当前批注，`submit` 限于绑定表的 `table.set_values`、`table.insert_records`、`table.delete_records`，不开放 SQL、浏览目录树、上传或保存快照。通用快速入口 `config.toolbar.zones.quick.items` 可分别声明 `form`、`upload`、`footprint`、`note` 及各自的 `target`，`selection` 通过来源、标题列、过滤列和参数名声明可关联记录。

字符串里可以用 `{{event.<参数>}}` 和 `{{config.<键>}}`。在 Desktop 里，选中控件后属性面板的“交互”一节可以编辑这些处理。

画布有设计态和运行态，用工具栏上的 ▶ / ✎ 切换。设计态下点击是选中和移动，事件不执行，Block 角上提示“未执行”；运行态下点击才执行，执行者就是点击的人，用他的权限，一个事件的所有 `write` 合成一次可撤销的提交。重新构建、刷新、其他端收到同步都不会重放事件。HTML 控件在用户第一次在其中点击或按键之前不能发出事件。

`actions`（`manifest_version` 4 起）是实例工具栏上的按钮，每个是 `{ id, title, icon, modes, needs, run }`。`run` 的处理除了上面四种，还有 `config`（改实例自己的属性）和 `forward`（交给运行中的 HTML 控件，它用 `aiws.on('action:<id>')` 接收）。

## 便签墙与讨论

普通画布可以先放置空便签，再输入文字。在同一次 `doc.commit` 中创建 `kind: "note"`、`body: ""` 的注释和通过 `source_ref` 指向它的 `note` Cell。便签墙发帖或设置 `notify_all: true` 时需提供正文或配图。

便签墙是内置布局控件。将 `buckyos.container` 的 `kind` 设为 `sticky-note-wall`，`layout.mode` 设为 `free`。画布可用 `config.default_note_wall: {"entity_id":"wall-id"}` 指定默认墙，快捷发帖的 `target` 仍指向画布。手机全屏需给墙设置 `placement.viewport.device: "phone"` 和 `fill: "primary"`，并将画布的 `config.extend_to_edges` 指向墙。

每个直接子级都是 `view.type: "note"` 的 Cell，同一面墙内 `source_ref` 指向的主帖唯一。主帖放在内容文件夹。自动位置用 `payload.slot` 的 `s0`、`s1` 等编号，`placement.x/y` 都填 `"auto"`，宽高为正数。首次固定通过 `tree.move` 同时写入同一父级、`slot: null`、顺序和固定位置，`expect.rev` 填 Cell 的 `struct_rev`。横坐标是可移动宽度中的比例，纵坐标以行距为单位。`placement.slot_hint` 可记录原槽号。后续移动用 `tree.place`。恢复时重新选择可用槽位。遇到 `SLOT_CONFLICT` 先重读再分配。

配图用 `image_ref` 指向有读权限的本地 `buckyos.asset-ref`。有配图时正文可以为空。主帖清单 `checklist` 中每项包含稳定的 `id` 和 `text`。点赞与勾选分别用指向主帖的独立注释记录 `like` 布尔值和 `check: {id, checked}`。按作者取最后一次点赞操作，按清单项取最后一次勾选操作。回复数只统计包含正文的可见回复。

同一画布有多面墙时，跨页发帖必须配置默认墙。目标失效时编辑器会保留草稿。只有一面可见墙且未指定默认墙时，快捷操作会使用这面墙。主帖创建时可通过 `notify_all: true` 通知所有人，纯图片帖也可使用。

## 在自己的工作区里开发和调试

下面用 `buckyos` CLI 演示；Desktop（WebUI）里有对应的界面。CLI 的安装和登录见[搭建开发环境](dev-environment.md)。

### 准备一个开发用的工作区

```bash
buckyos aiws ws-ensure ext-dev --title "控件开发"
```

返回的 `workspace_id`（形如 `ws_…`）在后面的命令里用 `--workspace` 传入，下文记作 `$WS`。同名工作区已经存在时直接返回它。

### 新建源码目录

两种方式：

- Desktop：打开工作区，主菜单“插入”里的“工作区控件…”，点“新建控件…”，填名字、选种类和作者 DID，点“创建并构建”。Desktop 在你的 home 里建好骨架（`/home/<你>/AI Workspace/<工作区>/controls/<名字>/`），立即构建，并在画布上放一个测试实例。画布上选中几个 Block 后用“定义为控件…”，可以直接生成一个组合控件。
- CLI：在一个新目录里生成包骨架，样例是声明式控件（`aiws/controls/hello/` 下有 `component.json`、`declarative.json`、`AGENT.md`），加 `--composite` 则样例是组合控件：

  ```bash
  mkdir hello && cd hello
  buckyos pikg init . --owner did:bns:alice --kind aiws-controls --source ./aiws
  ```

### 构建

```bash
buckyos aiws build ./aiws/controls/hello --workspace $WS
```

- 本地目录的文件随请求上传；单次超过 4 MiB 时，最大的几个文件先上传到你的 `exports` 应用对象桶再按引用传。目录也可以是 Zone 里的路径，例如 `"/home/alice/AI Workspace/Demo/controls/kpi-card"`。
- 成功是一次提交：定义、源码快照和构建记录一起写入，画布上所有实例立刻更新。结果里有定义的 `def_entity_id` 和身份 `ident`，同时写进目录里的 `.aiws-build.json`。
- 失败时什么都不提交，返回 `BUILD_FAILED` 和诊断列表，每条有 `file`、`line`、`col`、`severity`、`message`，必要时还有 `code`、受影响的实例 `instances` 和依赖它的定义 `dependents`。
- `--id-seed` 对应 `ext.build.id_seed`，在干净工作区构建时可复现定义和源码目录 ID。用于模板发布时，先放置实例并绑定来源，再用 `ext.export_template` 获取模板和控件清单，用 `ext.export` 的 `purpose:"package"` 导出控件及依赖。模板的 `requires.controls` 和 `requires.host_api` 要与包清单和实际文件一致。
- `--dry-run` 只检查不提交。`--watch` 和 Desktop 的“保存即构建”依赖 Zone 文件服务推送变化（`watch.sse`），当前的文件服务不提供：`--watch` 返回 `UNSUPPORTED`，“保存即构建”不可用。修改后手动执行 `build`。
- 定义默认放在工作区的 `data/extensions` 文件夹，`--folder` 可以换。

### 放到画布上

Desktop：插入目录的扩展页签里选这个控件，按 `config_schema` 和 `bindings` 生成的表单填好属性、选好数据，确定。

CLI：

```bash
buckyos aiws place did:bns:alice#hello-kpi --workspace $WS --surface <画布 id> --bind "tasks=<表的实体 id>"
```

不给 `--bind` 时按默认规则选数据（见 [AiWorkspace：控件与组合](../../doc/zh_CN/aiworkspace.md#控件与组合)）：工作区里只有一份能接受的数据就直接绑上；有多份、需要人来选时以 `NEEDS_UI` 失败，并说明要给哪个绑定。

### 修改和多人协作

- 改源码后重新构建，所有实例按新实现显示。
- 如果改动收窄了实例依赖的接口（例如重命名绑定、删除实例在用的槽位或事件），构建失败并列出受影响的实例。这时用 `--migration <文件>` 给出迁移，格式和升级时相同（见“安装与复用”）。
- 别人也要改这个控件时，先拉取：`buckyos aiws pull <def_entity_id> --workspace $WS --out ./hello-kpi --local`，得到工作区里的源码快照和基线。改完再构建。
- 如果在你拉取之后又有人构建过，你的构建会被拒绝（`REVISION_CONFLICT`，原因 `BUILD_BASE_STALE`），提示先拉取再合并。确实要覆盖时加 `--force`。Desktop 的控件详情里有对应的“构建”“拉取”按钮。

### 构建仓库里的示例

把 `src/frame/aiworkspace/examples/hello-controls/controls/` 复制到自己的目录，按依赖顺序构建：先 `hello-kpi`、`hello-card`，再 `hello-board`（它依赖 `hello-card`）。`control-examples` 也一样，例如 `buckyos aiws build <目录>/tv-screen --workspace $WS`。

## 导出与打包

构建进工作区的控件可以导出成一个 bundle，再打成 `.pikg` 包（BuckyOS 的包格式）：

```bash
buckyos aiws ext-export <定义 id>,<定义 id> --workspace $WS --out ./pack \
  --name hello-controls --version 0.1.0 --owner did:bns:alice --pikg
```

- 导出的是工作区里已构建的版本，不是你本地还没构建的修改。依赖的控件自动带上，同一个控件只带一次。
- 在 `./pack/aiws/` 下写出 `aiws-manifest.json` 和 `controls/<目录>/`；加 `--pikg` 再在 `./pack` 里打成包。`--migrations` 把各控件从旧版本升级的迁移写进清单。
- 加 `--install` 同时存进你自己的控件库，不需要管理员，也不经过安装流程；库里的 `pkg_id` 就是 `--name`（这里是 `hello-controls`）。自己开发、在自己的几个工作区之间复用，这样最简单。
- Desktop：“工作区控件”里勾选控件，点“导出所选（n）…”，可以选“设为对我所有工作区可用”“把 bundle 写到我的 home”“生成 .pikg”。

包清单 `aiws-manifest.json` 的主要内容：`manifest_version`、`purpose: "aiws"`、宿主接口版本 `host_api`、`controls`（每项有 `ident`、`name`、`kind`、`version`、`digest`、`dir`、`title`、`deps`、`migrations`）和 `workspace_templates`。`digest` 是控件目录内容的摘要：把目录里每个文件的 `[相对路径, 内容的 sha256 十六进制]` 按路径排序成 JSON 数组，再取这个 JSON 的 sha256。

不要手工修改 bundle 里的文件：`digest` 对不上时打包会失败（`INVALID_PACKAGE: ... the files do not match the manifest digest`）。要改就改源码、重新构建、重新导出。

`pikg build` 只检查控件摘要、不重新计算，也不接受源码目录里的 `.aiws-build.json`，所以在源码目录里构建过或改过源码之后，要用 `ext-export --pikg` 打包。只有对 `pikg init` 生成后没动过的骨架，或者 `ext-export` 导出的 bundle，才能直接用 PIKG 工具打包。例如 `ext-export` 不加 `--pikg` 导出到 `./pack` 以后，在 `./pack` 里执行：

```bash
buckyos pikg init . --name hello-controls --owner did:bns:alice --kind aiws-controls --source ./aiws
buckyos pikg build dapp_meta
buckyos pikg pack dapp_dist
buckyos pikg info dapp_dist/hello-controls-0.1.0.pikg
```

`pikg info` 里 `app_type` 是 `aiws`，包里只有一个 `aiws` 子包。包最大 256 MiB、最多 4096 个文件。发布前用 `buckyos pikg sign` 签名；未签名的包在安装时风险等级更高。

## 安装与复用

### 控件库

每个用户有自己的控件库，存放装好的控件包。Agent 没有自己的库，用它所有者的库。系统预装的控件包在每个用户的库里都有。

- 安装包文件由 Zone 管理员完成：
  - Desktop 的“工作区控件”里点“导入 .pikg 文件…”。
  - `buckyos app install ./hello-controls-0.1.0.pikg`：经控制面板安装，管理员用私钥或密码登录都可以。用密码登录时，CLI 在提交前再问一次密码；脚本里不能交互，要用[搭建开发环境](dev-environment.md)里换来的 sudo 会话，否则报 `SUDO_REQUIRED`。
  - `buckyos aiws library install <文件>`：直接装进自己的库，只接受管理员用私钥登录的 `buckyos` 命令行会话（见[搭建开发环境](dev-environment.md)）；密码登录和控制面板的会话，即使带 sudo，也以 `PERMISSION_DENIED`（`install:session_not_allowed`）拒绝，改用上一条。
  - 管理员的可读写 Agent 也能安装，但包的风险等级高时（例如通过消息或链接拿到的、未签名又带 HTML 控件的包）会以 `PASSWORD_REQUIRED` 失败，需要交给所有者用密码确认。
- 用 `ext-export --install` 或 `template export --install` 存进来的，是你自己工作区里的控件，任何用户都可以这样做（见“导出与打包”）。
- 安装控件包不创建应用实例、不启动服务，`app list` 里看不到它。
- 版本按语义化版本处理：同版本不同内容、更低版本都会被拒绝，更高版本是升级。
- 查看：`buckyos aiws library list`，列出每个包的版本、来源、风险等级、谁批准的，以及包里的控件、依赖和模板。删除：`buckyos aiws library remove <pkg_id>`。

### 引入工作区

```bash
buckyos aiws ext-import <pkg_id>#did:bns:alice#hello-board --workspace $WS
```

`<pkg_id>` 从 `library list` 里取：装包文件得到的形如 `hello-controls.alice.bns.did`，用 `--install` 存进来的就是导出时的名字，如 `hello-controls`。只点名 `hello-board` 也会先把它依赖的 `hello-card` 一起引入，一次提交完成；工作区里已经有同一身份的控件时直接用那一份。Desktop 里是“工作区控件”的“从本机库添加…”。

引入后没有源码目录。想改就 `pull` 到自己的目录，改完构建进自己的工作区；身份仍是原作者的，来源信息保留。

跨 Zone 时，先在控件所在的 Zone 用 `buckyos aiws library bundle <pkg_id> --out bundle.json` 导出控件和字节，再在目标工作区所在的 Zone 用 `buckyos aiws ext-import --bundle bundle.json --workspace <工作区 id>` 引入。工作区里已经有同一控件时，默认保留原来的版本（结果是 `satisfied`）；加 `--upgrade` 才用 bundle 里的新版本升级。

### 升级

库里装了新版本，已经引入的工作区不会自动跟着变。在工作区里升级：

```bash
buckyos aiws ext-upgrade <定义 id> --workspace $WS [--migration m.json] [--dry-run] [--force]
```

Desktop 的控件详情里会出现“升级…”。

- 版本和来源相同时什么都不做。
- 引入后又在本地构建过的，返回 `EXT_LOCAL_CHANGES` 并列出差异，加 `--force` 才覆盖。
- 新版本收窄了接口时，按实例判断是否兼容，不兼容的列进诊断；给出迁移后在同一次提交里改写每个实例。迁移可以重命名、删除、补默认值（属性和绑定），重命名、移动槽位，重命名、删除事件，例如 `{ "did:bns:alice#hello-kpi": { "bindings": { "rename": { "tasks": "items" } } } }`。作者也可以把迁移写进包清单，升级时默认使用。
- 同包里它依赖的控件一起升级，依赖在前。实例的覆盖项和内容都保留。

## 模板

从头做一个模板的步骤、开发循环和升级办法见[开发工作区模板](app-aiws-template.md)，这一节是各项能力的参考。

模板是一份工作区或画布的快照，随控件包发布。它包括选中的画布、画布引用的数据、用到的控件定义（含依赖和源码快照）和指定的数据。

导出模板：Desktop 主菜单“画布”里的“保存为模板…”，或者：

```bash
buckyos aiws template export --workspace $WS --surfaces <画布 id> --id team-board --title "Team task board" \
  --param team_name:string:Team --reset tasks --out ./tpl --name team-kit --pikg --install
```

- `--category`：`workspace`（默认，用来新建一个工作区）、`canvas` 或 `paper`（加进已有的工作区）。
- `--param name:type[:default]`：创建时要填的参数，类型是 `string`、`number` 或 `boolean`，模板里用 `{{params.<名字>}}` 引用。
- `--reset`：新建时清空这些表的行。
- `--data`：额外带上的数据实体；`--meta`：附加信息。
- `--install`：同时存进你自己的控件库，`pkg_id` 是 `--name`。

Desktop 的“新建工作区”会按主题展示模板卡片。工作区模板可用 `--meta '{"topic":"travel"}'` 进入“旅游”，用 `--meta '{"topic":"development"}'` 进入“开发”，用 `--meta '{"topic":"demo"}'` 进入“Demo”。所有可用的工作区模板都在“全部”中。Team Trip 从 0.1.11 起在包内声明“旅游”主题。预装的“vibe coding工作台”声明“开发”主题，其模板引用为 `vibe-coding.buckyos.bns.did#vibe-coding`。未声明主题的旧包仍可在“全部”中找到。模板的 `category` 仍决定它能用于新建工作区还是添加画布。

导出结果是 `templates/<id>/`（`snapshot.json`、`objects/`、`chunks/`）加上清单里 `workspace_templates` 的一项，控件随包。装包本身不会创建工作区。使用：

```bash
buckyos aiws template list
buckyos aiws template create team-kit#team-board --title "我们组" --param team_name=Infra
buckyos aiws template create <pkg_id>#<模板 id> --workspace $WS --parent /surfaces --seed s1   # canvas、paper 类：加进已有工作区
```

每次新建都得到一个独立的工作区，之后库里的包升级不会自动影响它。其中的控件记录了来自哪个包，可以用 `ext-upgrade` 升级，画布和数据不变。加进已有工作区时按 `--seed` 重新分配 id，同一个种子再执行一次不会重复添加。

### 阅读排版、卡片和主题

用 `entity.set_props` 修改 Surface 的 `config.reading`，写入人需要本页的 `structure`。以下配置引用当前画布下的既有对象。页面、区域和数据源可以在同一 Commit 创建。客户端保存阅读位置和个人筛选，原画布的 `placement` 仍是编辑坐标。

```json
{
  "header": {
    "title": "活动议程",
    "title_field": { "entity_id": "meeting", "record_id": "main", "field_id": "subject" },
    "details": [{ "entity_id": "events", "aggregate": "count", "suffix": " 场" }],
    "art": "hero"
  },
  "regions": [
    { "layout": "single", "items": [{ "entity_id": "intro" }] },
    { "layout": "split", "items": [{ "entity_id": "agenda-view" }, { "entity_id": "venue-map", "phone": "separate" }] }
  ],
  "nav": [
    { "entity_id": "agenda", "label": "议程" },
    { "entity_id": "agenda", "label": "会场", "icon": "map", "art": "map", "target": { "entity_id": "venue-map" } }
  ]
}
```

标题和 `details` 可取可读表格的字段或记录数，支持 `prefix`、`suffix` 和 `separator`。字段不可读时用静态标题。导航文案、图标和图位由模板提供。`target` 必须属于指定画布，`phone:"separate"` 让手机通过导航单独打开。每个直接子 Cell 或数据控件只能在区域中出现一次。`columns` 为等宽两列。`nav` 可以切换画布或指定主体，标题栏和系统状态区仍由 Desktop 控制。表格的 `config.card` 可写成 `{"mode":"grouped","title":"subject","time":"starts","group":"room","common":"全场","summary":"abstract","action":"open"}`。角色填可见字段 ID。可选模式为 `timeline`、`grouped` 和 `summary`。备用时段用 `period`，状态用 `status`，显式图片字段用 `thumbnail`。缺少匹配的标题列时回到普通卡片。卡片的 `style`、`appearance` 和表上的默认卡片见“表的视图部分与表上的定义”。记录引用与人员可作分组字段。

在树表的 Block 上可配置单列摘要卡。以下示例将初始展开深度设为一层，子项默认收起。

```json
{
  "layout": "cards",
  "expand_depth": 1,
  "add_label": "添加活动",
  "card": {
    "mode": "summary", "style": "media", "action": "open",
    "title": "subject", "date": "starts", "end_date": "ends", "time": "slot",
    "thumbnail": "picture", "kind": "category", "summary": "detail",
    "status": "phase", "assignee": "owners",
    "paid": "actual", "quote": "estimate", "currency": "unit"
  }
}
```

`kind` 取单选项的图标，`end_date` 接受日期或日期时间，`assignee` 接受单人或多人。金额角色接受 `number`、`decimal`、`currency`，优先展示非空的 `paid`（含零），其次是 `quote`，可配文本或单选的 `currency`。可选角色引用的列隐藏、缺失或类型不匹配时省略该项。树表保留父子顺序，不按字段分组。`expand_depth` 与 `add_label` 写在 Block 的 `config` 中。树形摘要卡的搜索框查找标题和摘要中的文本。

流式画布的 `config.secondary` 可列出页面内的二级入口，如 `[{"entity_id":"report"}]`。目标 Block 使用 `placement.viewport.fill = "alternate"`，页面按可用的 Block 显示入口，打开后全屏查看，返回原页可继续浏览。

根 `config.theme` 由有 `manage` 权限的人修改。画布同名属性按需覆盖，Block 的 `config.look` 只采用 `styles[name].for` 与其类型匹配的样式，最后叠加实例 `config.tokens`。支持十六进制六位颜色 `paper/ink/card/primary/accent/border`、字号 `size`、间距 `spacing`、圆角 `radius` 和阴影 `shadow`。标题和正文字族可在 `tokens.heading/body` 选 `serif/sans/mono`，或在 `fonts.heading/body` 填 `{"family":"Travel","url":"https://example.org/travel.woff2"}`。外部字体按需请求，不写入包。打印只用本地字体及后备字族。

`variant` 选择 `palettes` 和 `art` 中的同名配置。`plain` 或 `images:false` 关闭插画。`header`、区域项和导航项的 `art` 指定图位名，主题里对应的 `art[variant][图位名]` 采用 `{"entity_id":"asset-id"}`。每个图片资源上限 512 KiB。槽位设为 `null` 可单独关闭。素材随模板、克隆和自包含导出迁移。读者无权读取、缺失或解码失败时收起图位。普通流式 Block 显示创建者须开启 `creators:true`，便签与回复仍分别显示各自的作者。

#### 从模板预览并导入主题

用 `doc.read` 读取 `root`，取 `content.key_revs["p:config.theme"]`，缺省为 0。调用 `ext.add_from_template` 时传入工作区 ID 和实际版本。预览和写入均要求工作区的 `manage`、根的 `read/update` 和 `data` 的 `structure`。

```json
{
  "workspace_id": "ws_example", "pkg_id": "team-trip.buckyos.bns.did",
  "template_id": "team-trip", "parent_id": "data", "theme_only": true,
  "expect_theme_rev": 0, "dry_run": true
}
```

预览返回合并结果 `theme`、题图 `previews`、新增图片数 `count`、模板摘要 `digest` 和主题版本 `theme_rev`，不推进工作区版本。确认时将 `dry_run` 改为 `false`，按原预览填入 `expect_digest` 和 `expect_theme_rev`，可指定 `variant`。遇到 `REVISION_CONFLICT` 应重新预览。此操作只导入主题和缺少的插画，阅读排版需在对应画布单独设置。

#### 旧工作区首次转换

升级库中的包只影响后续新建。已有扩展定义用 `ext.upgrade` 升级。旧模板如果用富文本作占位，用新版模板的 `meta.migration` 声明匹配和替换规则。`cells` 按实体 ID、父页面和配置标记匹配未改动的富文本占位，`surfaces` 指定页面，`defaults` 指定缺省配置，`pages` 描述旧实例生成的子页。替换时 `replace` 指定配置项，`copy_keys` 指定 `filter`、`bindings` 或 `on`，`remove` 指定要移除的原画布属性。需要工作区的 `manage`、`data` 的 `structure` 和对修改对象的 `update`、`structure`。管理员应先预览变更和未匹配项。转换与只导入主题分开执行。

例如，旧活动页 `agenda` 上的 `picker` 用富文本模拟选场按钮，新模板在同一位置放置了同 ID 的 HTML 实例。以下 `meta` 只匹配旧配置 `{"slot_picker":"legacy"}`。服务按模板快照定位父页面，对移动过、配置不同或正文已改的候选给出提示。

```json
{
  "migration": {
    "cells": { "picker": { "slot_picker": "legacy" } },
    "surfaces": ["agenda"],
    "defaults": { "agenda-view": ["card"] },
    "replace": { "agenda": ["params"] }
  }
}
```

```bash
buckyos aiws template migrate "$PKG#$TEMPLATE" --workspace "$WS"
buckyos aiws template migrate "$PKG#$TEMPLATE" --workspace "$WS" \
  --expect-digest "$DIGEST" --expect-epoch "$EPOCH" --expect-head-seq "$HEAD_SEQ"
```

已有子页可用 `pages` 项按固定 `id` 或 `prefix` 与 `marker` 匹配。`cell` 是页面 ID 后的块后缀，`match` 是原块配置，`from` 是模板里的目标实例。`config` 的 `"$value"` 取页面标记值，`inherit` 指定从模板页面复制的配置名，`within` 按子块后缀指定 `{from,config}`，只补缺少的映射。旧表缺少特定列时可用 `fallback_filters` 按视图指定 `{when_missing,filter}` 并提示管理员。自定义过滤器会保留。

WebSDK 的 `extAddFromTemplate` 接受 `AiwsTemplateMigration`，返回 `AiwsTemplateMigrationResult`。第一次对应 `ext.add_from_template` 的 `{workspace_id,pkg_id,template_id,parent_id:"data",migration:true,dry_run:true}`，不写入。检查 `changes`、`warnings` 后，经确认将 `dry_run` 改为 `false`，把预览的 `digest`、`epoch` 和 `head_seq` 分别传给 `expect_digest`、`expect_epoch`、`expect_head_seq`。遇到冲突应重新预览。

### 场景模板：模板要的数据

`workspace` 类的模板可以声明新建时必须给的数据（`manifest_version` 7 起），比如一次团队旅行的目的地和同行的人。数据的形状是一份 JSON Schema 2020-12 文档，用 URL 指定：官方的在 `https://ndn.buckyos.org/schemas/<名字>/v<主版本>.json`（`v0` 是草案，`v1` 起定稿、内容不再变），你自己的用自己域名下的 URL。业务 schema 在顶层写 `"x-buckyos:obj-type": "<类型名>"`（小写字母、数字和 `-`），新建时的数据按这个类型存成命名对象。

系统内置 `party`、`place` 和 `date-range`。业务 schema 由包携带。例如 Team Trip 生成器从包内 `src/schemas/` 将这三份文档及 `team-trip/v0` 一起传给 `ext.export_template` 的 `template.schemas`，安装和创建时无需联网获取 schema。导出时用 `--scene` 给出声明，用 `--schema-docs` 带上系统里没有的 schema 文档（它们放进 `templates/<id>/schemas/`，算在模板摘要里）：

```json
{
  "schema": "https://ndn.buckyos.org/schemas/team-trip/v0.json",
  "wizard": { "steps": [
    { "title": "Where and when?", "fields": ["/destination", "/month", "/days"] },
    { "title": "Who’s going?", "fields": ["/team_size", "/team_type"] },
    { "title": "Bookings and expenses", "fields": ["/accounting", "/currency"] },
    { "title": "Review your plans", "fields": ["/note"] }
  ] },
  "bindings": [
    { "from": "/members", "to": "group", "group": "companions" },
    { "from": "/lodging", "to": "table", "table": "places", "fields": { "title": "/name", "address": "/address", "category": { "const": "lodging" } } }
  ]
}
```

- `schema_obj_id`：定稿版本（`v1` 起）必须写，装包时按它核对文档；草案不写。
- `wizard.steps`：Desktop 向导的步骤和每步的字段（JSON Pointer）。不写时每个顶层属性一步。
- 创建请求按模板绑定数据并应用初始配置，不运行许愿格。
  - 画布、表格里能写 `{{params.<名字>}}` 的地方，也能写 `{{data:/指针}}`；
  - `to: "group"`：把人（`user_id` 或 `did`）加进模板权限设计里的组，没有账号的人只记在数据里；
  - `to: "table"`：数组的每一项写成表里的一行，字段取项里的指针，或者常量 `{ "const": … }`。
- 新建前在本地和服务端各校验一次，缺什么都报成 JSON Pointer 加原因，什么都不创建。`params` 也按声明的类型校验，不认识的名字会被拒绝。

```bash
buckyos aiws template list --schema "https://ndn.buckyos.org/schemas/team-trip/v*"
buckyos aiws template schema team-trip.buckyos.bns.did#team-trip
buckyos aiws template create team-trip.buckyos.bns.did#team-trip --title "京都四月" --data trip.json
```

Desktop 的“从模板新建”先展示卡片。普通场景模板的详情页显示 `description` 和后续步骤。点“继续”，向导依次渲染 `data.wizard.steps` 声明的页面，逐页校验，最后填写参数和工作区名称。返回详情后再继续会保留已填数据。人员字段支持本 Zone 的账号、联系人、DID 或名字。工作区信息的 `template_data` 记录 schema 和创建数据对象的 ObjId。

### 向导提示和初始配置

Team Trip 0.1.14 在随包导出的业务 schema 顶层增加 `x-buckyos:creation` 注解。`steps` 按 `data.wizard.steps` 的顺序提供本地化标题和说明，`fields` 以字段的 JSON Pointer 为键。每个字段需提供 `title`，用 `input` 选择控件，用 `initial` 指定初值。可用的控件有 `text`、`name`、`month`、`number`、`textarea`、`choice` 和 `currency`。向导默认要求填写每个可见字段，选填项需设 `optional: true`。`title_from` 指向建议工作区名称的来源，`title_suffix` 给出名称后缀。

例如，`/currency` 通过 `when: "/accounting"` 和 `equals: "on"` 控制显示，通过 `from: "/destination/name"` 和 `aliases` 离线匹配默认货币。用户可覆盖建议，匹配不到或有歧义时需手动选择。必填和格式约束写在 JSON Schema 中，CLI 和服务也会校验。

最后一步汇总输入并展示可展开的任务预览，其中包含 `prompt` 和 `{title, template, data}`。用户选择“给 Agent 创建（推荐）”时，Desktop 先调用 `ext.create_from_template`，再通过工作区的 Agent 对话发送任务说明、填写的 JSON 和含工作区 URI 的 `[aiworkspace context]`。重发时复用已建的工作区。“直接创建”、CLI 和单独调用创建接口均不发送消息。

向导可声明 `x-buckyos:creation.agent_request`，如 `{"table":"prep_jobs","kind":"full","title":{"zh":"生成全部计划","en":"Generate full plan"}}`。用户选择给 Agent 创建时，Desktop 在指定表追加任务，设置文本字段 `title`、`kind`、`author`、`created_at`、`snapshot`（本次 data 的 JSON 文本）和 `state`。任务记录 ID 随消息发出，重试沿用原 ID。状态由 `sending` 变为 `sent` 或 `failed`，已由执行方更新的状态保留。新建旅行时 Agent 先提交地点和大纲，再完成一份可编辑草案。组织者在筹备页另行决定估价、素材和采用。

服务端在新建工作区时应用模板的 `meta.setup` 规则。每条规则按 `when` 指向的输入值与 `equals` 比较，匹配后按 ID 省去指定的块（`omit_cells`）和可选表字段（`omit_fields`），或按输入指针设置字段默认值（`defaults`）。例如，以下规则在关闭记账时移除费用块和订单表里的金额相关列，开启时为订单和费用设置默认货币。

```json
{
  "setup": [
    { "when": "/accounting", "equals": "off", "omit_cells": ["expenses-1"], "omit_fields": { "bookings": ["currency", "quote", "paid", "billing"] } },
    { "when": "/accounting", "equals": "on", "defaults": { "bookings": { "currency": "/currency" }, "expenses": { "currency": "/currency" } } }
  ]
}
```

### 旅期未定的场景

在 `team-trip/v0` 中，`month` 用文本保留季节、月份或 `YYYY-MM`，`days` 是表示 1 至 999 天的字符串，`team_size` 和选填的 `team_type` 保留自然语言。关闭记账时省略 `currency`，开启时传三位大写货币代码。下面是一份可用的 `trip.json`。

```json
{
  "destination": { "name": "京都" }, "month": "2027-04", "days": "5",
  "team_size": "两家共 6 人", "team_type": "带老人和婴儿的家庭旅行",
  "accounting": "on", "currency": "JPY", "note": "午后留出休息时间"
}
```

已有名单时也可以只提交 `{"destination":{"name":"京都"},"members":[{"name":"甲"}]}`。确定日期后再修改实例摘要的出发日。创建时若提供 `dates`，其中的 `start_date` 与 `end_date` 都要填 ISO 日期。结束日早于起始日时，SDK 和服务均在 `/dates/end_date` 返回 `dateOrder`。工作区的 `template_data` 始终保留创建时的输入。

用普通表的一行表达一次到访，让行程、日历和待办表共用同一个 `base_date.ref`。日历控件第 4 版可通过 `bindings.plans` 读取普通表，通过 `bindings.choices` 读取候选组。这两项都要显式指定。例如，在已有日历和行程表的画布中放置日历控件时，可以传入以下参数。

```sh
buckyos aiws place calendar --workspace "$WS" --surface "$CANVAS" --bind "events=itinerary-events;todo=todos;plans=plan;choices=choices"
```

有时刻的安排进入时间网格，只有时段的安排按日列出，日期未知时保留相对日序，未安排的行单列。配置 `config.plan_fields` 可将字段角色映射到实际字段 ID，例如 `{"timezone":"start_tz"}`。日历将行程视为投影，点击后定位到源记录。独立事件仍写入 `events` 绑定的表。

可在工作区根设置中用以下声明约束候选。只有管理员可以改动这个设置。

```json
{
  "record_selection": {
    "members": { "entity_id": "plan" },
    "groups": { "entity_id": "choices" },
    "group_field": "choice",
    "selected_field": "selected"
  }
}
```

两个字段都用指向对方表的记录引用。用 `table.set_values` 和读到的格版本 `expect.rev` 更新候选组的选择。提交后的选中行必须属于该组。移走或删除选中行时，服务在同一次提交中清掉原选择。调用方也要有清除该格的权限，缺少权限会拒绝整次提交。并发改选发生冲突时，重读该格再确认。

### 固定模板中的 Block

服务及本地 WASM 支持协议 1.3 时，可在 `entity.create` 的 placement 中附加 viewport。已有 Block 先用 `doc.read` 读取完整 placement 和 struct_rev，再使用 websdk 的 `placeViewport(entity, viewport)` 生成操作。下例是原来没有几何的流式页控件。

```json
{"op":"tree.place","entity_id":"trip-days","expect":{"rev":17},"placement":{"viewport":{"anchor":"bottom-left","dx":16,"dy":12,"w":336,"h":56,"role":"toolbar"}}}
```

将 Surface 的 `config.interactive` 设为 `true` 可让编辑者打开画布时直接使用控件。用户手动切换设计或运行状态时，以当前窗口的选择为准。写操作仍按目标权限校验。

可选的 `viewport.device` 为 `phone` 或 `desktop`，省略时适用所有设备。可选的 `viewport.phone` 仅覆盖手机的 `anchor`、`dx`、`dy`、`w`、`h`，其他值继承外层。工具栏可在电脑顶部、手机左下角显示。浮动 HTML 工具栏调用 `aiws.expand(height)` 时向画布内侧展开，底部锚点向上展开。高度受可用区域限制，内容较长时需在控件内滚动。

```json
{"anchor":"top-left","w":640,"h":64,"role":"toolbar","phone":{"anchor":"bottom-left","w":260,"dx":8,"dy":8}}
```

普通 Block 的 `viewport.fill` 可设为 `primary`（默认全屏）或 `alternate`（切换时全屏）。单页只显示一个全屏主体。多个默认主体按画布顺序选择首个可读项。自由画布上，手机专用的默认主体（`device:"phone"`）是该画布的手机主页。从备用主体返回时优先回到上一个主体，回到主页后由外层处理返回操作。为地图和表格同时保存原位与手机全屏设置时，可分别写入以下 placement。

```json
[
  {"x":32,"y":84,"w":800,"h":640,"viewport":{"anchor":"top-left","w":800,"h":640,"device":"phone","fill":"primary"}},
  {"x":864,"y":84,"w":480,"h":640,"viewport":{"anchor":"top-left","w":480,"h":640,"device":"phone","fill":"alternate"}}
]
```

Surface 的 `config` 可为下列各项指定单个引用或引用数组。每项仅在目标 Block 在手机上全屏显示时生效。

- `"extend_to_top":{"entity_id":"overview-table"}` 让 HTML Block 或原生地图的背景铺到悬浮标题栏后方。顶部有其他工具栏需要避让时，保留原有间距。宿主在 iframe 内实时更新 CSS 变量 `--aiws-inset-top`，表示顶部被遮挡的高度。用 `var(--aiws-inset-top, 0px)` 给文字、按钮和弹窗留出空间。
- `"extend_to_bottom":{"entity_id":"overview-table"}` 让 Block 的背景铺到画布可见区域的底边，包括屏幕底部的安全区。软键盘缩小可见区域时，背景延伸到键盘上方。HTML Block 可用 `--aiws-inset-bottom` 读取额外延伸的高度，用 `--aiws-bottom-toolbar-inset` 读取从 Block 底边到下方悬浮工具栏上沿的距离。后者随工具栏移动而更新，不计单独的快捷按钮。手机行程列表在底边渐隐。避让空间放在可滚动内容的末尾，让最后一项能滚到快捷按钮上方。旧宿主上请用 `var(--aiws-bottom-toolbar-inset, 0px)` 提供回退值。
- `"extend_to_edges":{"entity_id":"places-map"}` 让目标铺到画布四边。Team Trip 的行程列表（`primary`）启用顶部和底部延伸，切到地图（`alternate`）后底图延伸到四边，标记和详情仍避开标题栏和悬浮按钮。

自由画布保留外层 x、y、w、h 和原有 rotation。偏移从角向内量，单位为 CSS px。可选角色 `toolbar` 将控件放在普通浮动块上方。取消时使用 `placeViewport(entity, null)`。跨画布移动使用含完整 placement 的已读实体。修订冲突时让作者重新确认，避免覆盖远端改动。

仅 Surface 直接孩子支持。Cell 可用 html、declarative、label、shape、richtext、table、directory，容器可用 todo、calendar、map、composite。组合面板整体固定，孩子仍在 slot 中。先解除跨边界的端点绑定。HTML 的启动、权限和事件规则不变。示例见 `src/frame/aiworkspace/examples/floating-block/`。

## 给 Agent 写的自述

`AGENT.md` 告诉 Agent 这个控件是做什么的、什么时候用、绑定什么数据、属性和事件的含义。Agent 没有 Desktop，靠 CLI 和这份自述使用控件：从库里找到控件、读自述、引入工作区、放到画布上。HTML 控件如果自己决定绑定（`on_bind: "script"`），要在自述里写清楚 `place` 时该给哪些 `--bind`。写法参照示例里每个控件目录下的 `AGENT.md`。

## 表的视图部分与表上的定义

模板和扩展包里的表可以带两样声明，都写在表的 payload 里，用 `entity.set_keys` 修改（键 `view`、`config`，需要表的 `structure`）。WebSDK 的 `tableView(table, view)`、`tableConfig(table, config)` 生成这两个操作，命令行是 `buckyos aiws table view|config <表> [--json …|--json-file …|--off]`，不带定义时打印当前值。导出模板、克隆工作区时，定义里的表引用和资产引用按新 ID 重映射，SQL 和别名不变。这些格式属于文档格式 1.4。

### 视图部分

```json
{
  "view": {
    "tables": { "places": { "entity_id": "places" }, "media": { "entity_id": "place_media" } },
    "columns": {
      "place_address": "(SELECT l.address FROM places AS l WHERE l._id = self.place)",
      "place_cover": "(SELECT m.\"image#raw\" FROM media AS m WHERE m.place = self.place AND m.\"role#raw\" = 'cover' AND m.\"image#raw\" IS NOT NULL ORDER BY m.priority DESC NULLS LAST, m._id ASC LIMIT 1)"
    }
  }
}
```

- `tables` 给出别名和它绑定的表。只能绑定有记录的表，最多一层：被绑定的表若自己有派生列，这里读不到那些列。绑定期间被绑定的表不能删除。
- 有记录的表写 `columns`：键是本表已登记的字段 ID，值是一个按记录求值的表达式，结果类型要和字段类型相符。`self` 是本条记录。列按字段 ID 读，`_id` 是记录 ID；记录引用列读出的是被引用记录的 ID；`"<字段>#raw"` 读存储值（选项 ID、规范引用），不带 `#raw` 读显示值。派生列不能写入，也不能被本表的其他派生列引用。注意临时查询（`doc.query`、`buckyos aiws sql`）按字段的显示名读列，视图部分按字段 ID 读，改字段名不影响视图部分。
- 没有记录的表在创建时写 `data_mode: "view"`，视图部分写 `sql`（一条 SELECT）和 `row_key`（标识一行的结果列）。结果列要和表登记的字段一一对应。这种表只读，不能和 `embedded` 互相转换。
- 被绑定的表在一条查询里只读一次，按行查找（如 `WHERE m.place = self.place`）由引擎自动建索引，不必为性能改写成连接。查询上限是 2 秒、5000 行、4 MiB，超时报 `LIMIT_EXCEEDED`。1000 条行程配 1000 条素材、两个派生列时，服务端和浏览器副本读一页都在 0.3 秒以内。
- 保存时内核检查语句：只读、只读绑定的表、不读另一张查询表、不读自己。不合规的提交被拒绝。读的人看不到某张绑定表时，派生列为空并带 `view_dependency` 诊断；查询表整张报 `DEPENDENCY_UNAVAILABLE`。
- 单元格公式（`{"$formula": …}`）已经删除，写入会被拒绝；旧包里的公式单元格导入后是空的。

### 表上的定义

```json
{
  "config": {
    "layout": "cards",
    "card": { "mode": "summary", "style": "cover", "title": "title", "summary": "address", "status": "category", "thumbnail": "cover" },
    "form": "place-edit",
    "forms": [{
      "id": "place-edit", "title": "地点", "schema_id": "buckyos.place@1",
      "fields": ["title", "category", "address", { "editor": "map-point", "title": "位置", "fields": { "lat": "lat", "lon": "lon" } }, "note"]
    }],
    "displays": [{
      "id": "restaurants", "title": "餐厅", "schema_id": "buckyos.place@1",
      "filter": { "op": "cmp", "field_id": "category", "operator": "eq", "value": "food" },
      "sorts": [{ "field_id": "title", "direction": "asc" }], "fixed": ["sorts"],
      "config": { "layout": "cards", "card": { "mode": "summary", "style": "media", "title": "title", "summary": "address", "thumbnail": "cover" } },
      "form": "place-edit", "create_defaults": { "category": "food" }
    }]
  }
}
```

- `layout` 和 `card` 是绑定这张表的表格块的默认值，块自己的 `config.layout`、`config.card` 优先。`layout` 取 `grid`、`cards` 或 `board`（看板，需要一个单选字段；`config.board.field` 指定分栏字段，缺省用卡片的 `status` 字段，再缺省用第一个单选字段）。
- `forms` 最多 32 份，`id` 唯一。`fields` 按顺序列出字段 ID，或 `{ "group": "标题", "fields": [...] }` 分组，或 `{ "editor": "map-point", "fields": { "lat": …, "lon": … } }` 把纬度和经度合成一行。可在任一栏或选点器中粘贴一对坐标（纬度在前），也可在地图上选点。两个值在一次提交里一起写，均为可选字段时可同时留空。`create`、`edit` 可分别给出新建和编辑用的字段列表。必填且没有默认值的字段即使没列出，新建时也会被问到。派生列和提交者字段不会出现在输入里。`form` 是默认表单的 `id`；表格块的 `config.form` 可改选另一份。普通地图从“添加地点”打开第一张绑定地点表的默认表单，编辑地点时用所属表的默认表单。`buckyos.place@1` 表单同时列出 `lat` 和 `lon` 两个普通字段时，宿主会自动合成一行。要从 Google 地图分享文本预填名称、地址、链接和主位置，在新建表单中保留 `title`、`address`、`url`、`lat`、`lon`。
- `displays` 最多 32 份。一份展示定义是过滤、排序、`fixed`（`["sorts"]` 表示读者的个人排序不替换它）、块配置（`layout`、`card`）、表单和新建默认值（`create_defaults`，新建时预填，用户可改）。在块上选用展示定义是把它写进这个块（`filter`、`sorts` 和 `config.display/fixed/form/create_defaults/layout/card`），不是活引用：表上的定义以后再改，已经选用的块不变。
- 多个方案共用一张树表时，可在单个表格块写 `config: {"partition_field":"draft","create_defaults":{"draft":"A1"}}`。分区字段取同名默认值，支持非空字符串、数字或布尔值。标准表格编辑器只显示该分区，锁定分区字段，新建和粘贴的每一层都带入该值。移动、改期和删除会读取本分区完整的树，包含折叠项和被其他筛选隐藏的项。记录选择器也会筛选带同名分区字段的关联表。请给块的 `filter` 同时写入相同等值条件，供其他视图查询使用。分区只约束该块的编辑操作，访问权限仍由表的 ACL 控制。
- 定义写在表自己的 `config` 里，按这张表的字段 ID 书写。引用的字段不存在、过滤或默认值用了字段没有的选项时，这份展示定义不可选并列出缺的字段；表单里对不上的条目被略过，成对输入对不上时退回逐个字段输入。`schema_id` 说明定义是为哪种标准表写的。要把一份定义用到字段 ID 不同的同类表上（比如把“餐厅”搬到场馆表），先用 `src/frame/aiworkspace/controls/tabledefs.ts` 的 `bindRoles`、`bindDefinition` 把角色换成那张表的字段 ID 再写入；宿主第一期不自动做这一步。
- 卡片的 `style` 取 `compact`（只有文字，不请求图片）、`media`（小图在旁）或 `cover`（16∶9 大图在上）；不写 `style` 的旧卡片保持原样。`thumbnail` 是本行的图片引用字段，可以是派生列。`thumbnail` 为空时可回退到关联照片。摘要图文卡在图片为空或不可读时显示选项图标或占位。
- 卡片的 `appearance` 可写 `accent`、`primary`、`border`、`ink`、`card`（颜色：`#rrggbb`，或 `{ "field_id": "period" }` 取该记录在这个单选字段上所选选项自己的颜色）、`heading`、`body`（`sans`、`serif`、`mono`）、`size`（12–28）、`radius`（0–32）、`spacing`（4–32）、`shadow`（0–20）。字体和数值可以按记录变化：`{ "field_id": "period", "cases": { "evening": "serif" }, "default": "sans" }`。超出范围的数值被夹到范围内，引用不到的字段被忽略；对比度不够时宿主改用主题里可读的颜色。
- 摘要卡片（`mode: "summary"`）支持两个独立的配置项。树形卡片设置 `actions: "menu"` 时，右上角的「⋯」替代详情箭头和底部操作栏，菜单按权限提供待办、附件、加子项等操作，点卡片仍可打开详情。设置 `amount_position: "status"` 时，金额紧跟状态，负责人排在其后。优先显示 `paid`（包括 0），为空时显示 `quote`，都为空则不显示金额。两项省略时沿用原布局。

### 为摘要卡片编写 render

换字段、调颜色、挪动金额或收起操作栏，用上面的卡片选项就够了。当同一张表中的记录需要不同的内部结构时，可以给 `layout: "cards"` 的摘要卡片指定单卡函数。比如把机票排成登机牌、酒店排成入住凭证，其余记录沿用内置卡。跨行核算放在表视图或业务逻辑里。看板、时间线、分组卡片、表单和单元格沿用原来的显示方式。

最快的试写方法是在「卡片设置」选「摘要」，在「卡片内容」下按当前字段生成示例。修改 JSX 和 CSS，切换样本，核对返回结果和报错位置。预览不提交数据。工作区管理者点「构建并应用」会创建一份新的受信定义，再把引用保存到所选范围。编辑副本不会覆盖原定义。选择「内置卡片」即可去掉引用，原来的字段和外观仍然保留。

从模板引入时，在现有的 `config.card` 上增加 `renderer`。块级 `card` 整体覆盖表默认值，写回时保留完整配置。下面的 `booking-card-def` 要换成当前工作区中定义的实体 ID。版本 1 指单卡函数接口，更新包仍走原有控件的版本与信任流程。

```json
{
  "layout": "cards",
  "card": {
    "mode": "summary", "style": "media", "title": "subject", "kind": "category",
    "thumbnail": "cover", "status": "state", "paid": "paid", "quote": "estimate",
    "renderer": { "entity_id": "booking-card-def", "version": 1, "fields": { "billing": "charge" } }
  }
}
```

定义沿用 HTML 控件包的构建、安装和权限检查。在 `component.json` 里使用 `kind: "html"`、`host_api: 8` 和 `"entry": {"html":"card.json","js":"render.jsx","css":"card.css"}`。宿主识别 `card.json` 标记后交给卡片 Worker 处理。最小的文件内容是 `{"card_renderer":1}`。要增加上例的计费方式，写成以下内容。

```json
{
  "card_renderer": 1,
  "roles": { "billing": { "types": ["select"], "required": true } }
}
```

最多声明 16 个额外角色，不能与内置角色重名。每个角色用 `types` 指定字段类型，可用 `options` 限定必需的选项 ID，或用 `ref_purpose` 限定引用用途。用 `renderer.fields` 按字段 ID 显式绑定。可选角色允许留空。换表时同时重绑卡片字段和额外角色，单独引入控件后使用目标工作区返回的定义 ID。把整页保存为模板时会带上可读的卡片定义，应用模板时会改写引用。

`render.jsx` 只接收当前记录中已绑定且可见、可读的角色。单选取选项 ID，引用只给出有值标记或空值。树上下文有 `isChild`、`depth`、`hasChildren`、`folded`。例如只重排酒店卡片，可以这样写。

```jsx
function render({ row, isChild, Field, Amount, Action, DefaultCard }) {
  if (row.kind !== "lodging") return <DefaultCard />
  return (
    <article className="stay">
      <header><Field name="status" /><Action name="more" /></header>
      {!isChild && <Field name="thumbnail" />}
      <h3><Action name="fold" /><Field name="title" /></h3>
      <Amount prefix={isChild && row.billing === "included" ? "分摊" : ""} />
    </article>
  )
}
```

- `Field` 使用角色名，沿用原生格式、编辑和图片权限。`Amount` 优先实付（含 0），再取报价，两者都缺时连前缀一起隐藏。`Action` 只接受 `fold`、`more`、`open`。宿主补齐遗漏的折叠和菜单入口，按当前权限执行操作。`DefaultCard` 只能作为整张卡返回。
- 使用函数声明、局部组件、`const`、解构、`if`、短路和三元表达式。只允许受控的排版元素、文本、`className` 和原生组件。没有 DOM、导入、网络、表查询、事件脚本或 HTML 宿主桥。每个列表使用一个 Worker，按虚拟窗口分批求值，结果在 Worker 和宿主分别校验。单行最多 128 个节点、12 层嵌套和 8192 个文本字符。
- `card.css` 最多 16 KiB，只作用于卡片内作者创建的元素。可用标签、类和后代选择器，支持常用的 flex、grid、间距、边框、字体和颜色。主题变量有 `--cards-accent`、`--cards-primary`、`--cards-paper`、`--cards-border`、`--card-bg`、`--card-ink`、`--card-heading`、`--card-body`。例如 `.stay { display: grid; gap: 8px; }` 和 `@container (max-width: 320px) { .stay header { flex-wrap: wrap; } }`。禁止外部资源和任意样式注入。
- 单行执行或输出校验失败时，仅该行使用内置卡。定义不可读、未受信、版本不符、必填角色缺失、Worker 不可用或整批超时，均可回退。保留有效的内置字段映射也方便旧客户端读取。

完整示例在 `src/frame/aiworkspace/examples/card-renderer/`。复制目录并修改 `component.json` 的作者和名称。用已安装 Desktop 依赖的源码树，在仓库根目录运行下面两条命令。第一条需要支持直接加载 TypeScript 的 Node.js（如 22.18 及以上的 22.x 或 24.x）。

```sh
node src/frame/desktop/scripts/build-card.mjs ./booking-card
buckyos aiws build ./booking-card --workspace "$WS"
```

第一条把受限 JSX 转换成 `card.json` 里的 `program`，修改源码后可重复执行。无需手写指令。预编译结果缺失、源码摘要不匹配或浏览器无法计算摘要时，Worker 按需加载解析器。摘要只用于检查源码是否更新，信任由整个控件定义提供。第二条构建工作区定义。发布和跨工作区安装沿用控件包流程。

## 给记录添加附件、原单与待办

把以下配置写入协作表的 `payload.config`。各项可独立使用。引用均使用工作区实体 ID，字段映射使用字段 ID。

```json
{
  "attachments": {
    "shared": { "entity_id": "booking-files" },
    "private": { "entity_id": "private-files" }
  },
  "order_source": {
    "source": { "entity_id": "order-sources" },
    "title": "title", "paid": "paid", "currency": "currency"
  },
  "related_todos": {
    "source": { "entity_id": "todos" },
    "field": "booking", "defaults": { "category": "booking" }
  },
  "tree_notice": "改变层级后请核对计费归属。删除记录会保留待办和凭证。"
}
```

- 为附件创建两个独立的 `buckyos.dir`。仅在私有目录上设置 `payload.meta.private = true`。目录成员的 `dir.link.item` 指向协作行。卡片按访问者可读的目录批量取成员并按行显示，解除关联保留成员。上传到共享目录需要确认，转交人员字段不会变更 ACL。
- `order_source.source` 绑定 [标准订单来源表](../../src/frame/aiworkspace/schemas/standard-tables.md#buckyosorder1)，`target` 指向协作表。在线服务声明 `order_version = 1` 时才开放受限原单和私有凭证。两者分别授权，权限覆盖对应的整张表或目录。不要在共享行、宏、提示词或分享包里复制来源键、完整原单或私有文件信息。
- WebSDK 的 `orderToSourceRecord(raw, {target:{entity_id,record_id}, history, accounting})` 以目标行的完整版本记录生成预览，确认后把新增的来源版本和用户勾选的协作字段放在同一个提交中。用 `readOrderSource(values)` 复核回读。被引用的文件需要事先上传并保持独立授权。关掉记账时同时省去 `paid`、`currency` 两项映射。
- `related_todos.field` 指向 `buckyos.todo@1` 上可空的记录引用列，`ref_table` 为本协作表。卡片快加会填此引用和 `defaults`。树表删除会保留任务并清除失效引用。任务的 `parent` 始终指向任务。
- 在流式页面的待办 Block 上设置 `config.fit_content = true` 和 `config.create_defaults = {"category":"booking"}`。列表随页面滚动，快加和粘贴沿用默认分类。把以下选择器放在 `bindings.items.selector` 上，可同时显示关联任务和还没选记录的分类任务。移动、删除仍以可操作的整棵任务树为准。

```json
{
  "kind": "table_query", "tree": false,
  "filter": { "op": "or", "args": [
    { "op": "cmp", "field_id": "booking", "operator": "is_not_empty" },
    { "op": "cmp", "field_id": "category", "operator": "eq", "value": "booking" }
  ] }
}
```

## 足迹表与卡片

先检查 `ws.get_info` 的 `footprint_version`。值为 1 时可用 WebSDK 的 `standardTableOp("footprint", args)` 建表，或用 `footprintFields("zh", { place: "places", item: "itinerary-events" })` 声明本地关联。用 `ndn.buildFootprint` 构造正文，提交 `addFootprint(sourceId, object, { expect, place, item })` 返回的操作。首次写入用 `"absent"`，更正带上一版本 ID 和原版扩展。客户端不能指定提交者和核验状态。只对已授权的本人数据调用 `personalFootprints` 去重。向外提供副本时用 `redactFootprint` 去掉原件与敏感字段，再计算新 ID。

当 `ws.get_info.postcard_version === 1` 时，快速打卡可以随足迹原子提交一张 1200 × 1280 的 PNG 明信片。分别上传透明成品章、明信片和可选的照片副本。把成品章的 `cyfile` 写入正文的 `stamp`，照片写入 `attachments`。在操作外层传明信片的文件 ID，例如 `{ ...addFootprint(sourceId, object, { place, item }), postcard: imageId }`。配对的两条足迹要保留相同的完整地点快照和本地地点、活动关联。

读取足迹行后，先核对 `meta.stamp.footprint_id` 等于当前 `values.footprint_id`。仅修改本地关联时保留原图。更正正文后，新版本需另附成图。预览时调用 `asset.stream_url`，传入 `{ workspace_id, object_id: meta.stamp.postcard, postcard: { source_id, record_id, footprint_id, export: false } }`。作者本人和对来源表有 `export` 权限的读者可取回原图，其他读者只获得缩小的预览。仅在返回 `can_export: true` 时提供保存入口，保存时用 `export: true` 重新请求。服务端在发放地址和读取时都核对记录版本与当前权限。

新建足迹时可向 `ndn.buildFootprint` 传入 `origin`。普通网页只需传 `origin: { url: 'https://travel.example/trips/42#visit-7' }`，无需应用标识。请使用稳定的 HTTP(S) 绝对网址，避免写入登录令牌。网址中的查询参数和片段会随足迹一起保存和分享。

`url` 和 `app_id` 至少填写一项，也可同时填写。AIWS 还填写 `workspace_id`、`source_id` 和 `record_id`。可用 `footprintRecordId({ actor, visit_id, kind })` 预先计算记录 ID。更正时把原对象作为第二个参数，导入时直接使用原对象。`redactFootprint` 生成的副本会去掉整个 `origin`。

跨工作区汇总时，将本人明确授权的表传给 `readPersonalFootprints(client, [{ workspace_id, source_id }])`。SDK 核对各工作区的登录 DID 和源表 schema，按记录身份去重。同一身份有多个版本时保留输入顺序中最后一个已核验版本。

外部对象用 `importFootprint(sourceId, object, footprintId, { jwt })` 导入。服务端可从 `did:dev` 提取 Ed25519 公钥，验证签名、署名与正文 ID。无可用公钥时省略 `jwt`，导入结果标为来源未核验。验签失败的请求会被拒绝。

表格的 `config.layout` 可选 `grid`、`cards` 或 `board`。`item_style` 缺省或为 `default` 时使用普通卡片，`auto` 使用推荐样式。足迹表支持 `footprint.passport`、`footprint.timeline`，地点表支持 `place.compact`。这些内置样式依赖源表完整 schema 和可见列，使用时只需要配置。

## 对应实现

- `src/frame/aiworkspace/controls/placeDetail.ts` 定义地点详情字段、动作和引用校验。Desktop 的 `ui/controls/schedule/placeDetail.ts` 管理实例，`ui/controls/map/PlaceDetail.tsx` 渲染面板

- `src/frame/aiworkspace/README.md`：“Extension controls”一节，扩展控件的完整契约
- `src/frame/aiworkspace/schemas/`：`component.schema.json`、`composition.schema.json`、`block-def.schema.json`、`aiws-manifest.schema.json`、`template.schema.json`、`migration.schema.json`
- `publish/schemas/`：官方的场景数据 schema（`party`、`date-range`、`place`、`team-trip`）和定稿版本的锁文件 `schemas.lock.json`
- `src/frame/aiworkspace/store/src/scene.rs`：场景模板的 schema 集合、校验、声明的核对和绑定
- buckyos-websdk `src/aiws_scene.ts`：同一套校验（ajv），Desktop 向导和 CLI 共用
- `src/frame/aiworkspace/server/src/ext.rs`、`src/frame/aiworkspace/store/src/ext.rs`：`ext.*` 方法：构建、导出、打包、安装、引入、升级、模板
- `src/frame/aiworkspace/core/src/types.rs`：定义实体的校验、`manifest_version`、HTML 代码的信任标记
- `src/frame/aiworkspace/core/src/sqlview.rs`、`sqlauth.rs`：表的视图部分和 SQL 的读取规则；`types.rs` 的 `check_table_config` 检查表上的定义
- `src/frame/aiworkspace/controls/cards.ts`、`tabledefs.ts`：卡片的字段映射、样式和外观，表单和展示定义的解析
- `src/frame/aiworkspace/controls/cardRenderer.ts` 检查单卡定义、角色和返回节点，`src/frame/aiworkspace/examples/card-renderer/` 提供示例
- `src/frame/desktop/scripts/build-card.mjs` 预编译单卡函数，`src/frame/desktop/src/app/aiworkspace/ui/table/` 下的 `card.worker.ts`、`useCardRenderer.ts` 和 `CardContent.tsx` 负责隔离执行、批处理与原生交互
- `src/frame/aiworkspace/server/tests/ext.rs`：构建示例控件的测试
- `src/frame/aiworkspace/examples/registration/` 提供活动报名、场次联动和建页示例
- `src/frame/aiworkspace/store/src/template/migration.rs` 负责旧工作区匹配、预览和提交
- `src/frame/desktop/src/app/aiworkspace/ui/canvas/canvasOutline.ts` 管理手机大纲，`ui/phone/PhoneCanvasTree.tsx` 负责展示，`ui/controls/schedule/state.ts` 管理地图展示状态，`ui/canvas/useFloating.ts` 处理全屏延伸
- `src/frame/desktop/src/app/aiworkspace/ui/extensions/pages.ts` 和 `ContextAction.tsx` 负责从工作区定义建页及显示上下文动作
- `src/tools/buckyos-agent/aiws-packages/team-trip/make.ts` 演示如何构建、绑定和导出整套控件与模板，包内 `src/creation.ts` 提供向导注解和初始配置
- `src/frame/aiworkspace/store/src/template.rs` 在创建工作区时应用模板的 `meta.setup` 规则
- `src/frame/desktop/src/app/aiworkspace/ui/shell/` 下的 `workspaceTemplates.ts`、`NewFromTemplate.tsx`、`sceneBrief.ts` 和 `sceneWizard.tsx` 负责工作区模板分类、卡片、详情和创建向导
- `src/frame/desktop/src/app/aiworkspace/ui/extensions/`：Desktop 一侧：声明式解释器（`declarative.tsx`）、HTML 运行时和宿主接口（`htmlRuntime.ts`、`bridge.ts`）、事件与动作（`events.ts`、`actions.ts`）、“工作区控件”对话框（`ExtensionsDialog.tsx`）、定义为控件（`DefineControlDialog.tsx`）、保存为模板（`SaveTemplateDialog.tsx`）
- `src/frame/desktop/src/i18n/aiworkspace/ext.ts`：上述界面的文字
- `../buckyos-websdk/src/aiws_ext.ts`：源码检查、内容摘要、构建文件打包、骨架生成
- `../buckyos-websdk/cli/modules/aiws.ts`、`../buckyos-websdk/cli/modules/aiws_place.ts`：`buckyos aiws` 命令
- `../buckyos-websdk/cli/modules/pikg.ts`：`buckyos pikg` 命令（`--kind aiws-controls`）
- `src/frame/control_panel/src/app_install_frontdoor.rs`：`app install` 的安装规则（谁能装、何时要 sudo）

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS AI Workspace 扩展实现思路](<../../design/workspace/BuckyOS AI Workspace 扩展实现思路.md>)
