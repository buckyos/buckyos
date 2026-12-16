# AIWS Table 内核与扩展 TODO · 表的本体与视图、列表、卡片与记录表单

2026-12-14 · 待实施。核对基线为 `buckyos@000cb6fa1`、`buckyos-websdk@dece540` 和 Team Trip `0.1.11`。第 1 节记录现状，后文是设计和验收任务。示例中的新增配置尚未进入协议。第 2 节在 12-14 按 owner 的三条方向改写，E1–E8 的示例和验收随之调整，第 6 节是还要 owner 确认的取舍。

**P0 把数据和数据视图分开，不增加内核对象。** 一张表的定义有两部分：本体（字段和记录）和视图（只读 SQL）。两部分都可以没有，但不能同时没有。别的控件照旧绑定表，读到的始终是同一种逻辑表。写入只落到本体记录。内核任务见第 2 节，交付与验收见 E8。

owner 12-14 定的三条方向：

1. 表 = 本体定义 + 视图定义。不新增内核对象，别的控件消费表的接口不变。
2. 接受纯 SQL 构造的表，界面屏蔽它做不了的功能。不从自由 SQL 去证明哪些行可以编辑。
3. 查询一律跑 SQL，离线时查本地 SQLite。单元格公式整个删除，等新内核稳定、移植大型财务产品时，再按真实场景设计。

第一个验收场景从「新增行程」开始。用户打开地点字段，在地图上点已有餐厅，确认后回到行程草稿。找不到时可以原地建一个地点，再一并保存。筹备页表格、今日行程卡片和地图随即显示同一条行程。两天去同一家餐厅，应当有两条行程、一条地点记录。

**卡片的验收场景**见 E3.1–E3.2。普通表切到卡片就能看清标题和重点。Team Trip 总览用小图并排行程，日页用大封面。两次到访东山共用一张地点封面，上午和傍晚的时间、标题字体和强调色可以不同。换一次地点封面，两张卡片一起更新。

## 1. 已核对的边界

下文 `A/` 指 `src/frame/aiworkspace/`，`D/` 指 `src/frame/desktop/src/app/aiworkspace/`，`T/` 指 `src/frame/desktop/tests/aiworkspace/`，`P/` 指 `src/tools/buckyos-agent/aiws-packages/team-trip/`，`W/` 指同级仓库 `../buckyos-websdk/`。

### 地点在 AIWS 里是什么

**地点有标准 schema。AIWS 将它定义在表上，地点是该表中的一条记录。** 下列三种表示各有用途。

| 表示 | 数据与校验 | 实现依据 |
| --- | --- | --- |
| 标准地点表的记录 | `type_id = buckyos.table-source`，`schema_id = buckyos.place@1`。用表 ID 和 `record_id` 定位。表需声明标准列，可加自定义列。新记录只需 `title` | `A/core/src/standard.rs` 的 `PLACE_FIELDS`、`place_rules`，`A/schemas/standard-tables.md`，`W/src/aiws_schedule.ts` 的 `placeFields` |
| 独立记录实体 | `buckyos.record` 用自身的 `payload.schema.properties` 校验属性。Team Trip 没有为每个地点另外创建这种实体 | `A/core/src/types.rs` 的 `record_schema`、`validate_record` |
| 创建模板时的地点值 | `https://ndn.buckyos.org/schemas/place/v0.json` 要求 `name`。可省略 `geo`，提供时需同时给 `lat`、`lon`。住宿绑定将 `name → title`、`geo.lat/lon → lat/lon`，地址直接映射 | `publish/schemas/place/v0.json`、`P/src/schemas/place.json`、`P/make.ts` 的 `DATA`，`W/src/record_objects.ts` 的 `Place` 与 `RecordGeo` |

已核对模板导出的快照。源表 `places` 带 `buckyos.place@1` 和额外的 `tags` 列。`places-1` 展示这张表，`places-map` 绑定这张表。`plan` 是普通表，`place`、`origin`、`destination` 是指向 `places` 的 `object_ref` 字段。写入时沿用 SDK 的 `recordRef(tableId, recordId)`，选择器为 `table_record`。日期、时间、分组和先后顺序属于每次到访，重复访问不能覆盖地点本身。

### 已有能力与缺口

| 入口 | 已有能力 | 本次要补 |
| --- | --- | --- |
| `A/core/src/types.rs` 的 `validate_table_meta`、`is_url_table` | 表已按 `data_mode` 分两种：`embedded` 有本地记录；`url_query` 的行在远端，没有本地记录，SQL 不能读。`data_mode` 不可改 | 给表加视图部分，增加没有本体的表 |
| `A/core/src/sqlview.rs`、`A/store/src/sql.rs`、`A/core/src/params.rs` | 每张本地表有一张逻辑表，列按字段显示名命名，每个字段有显示列和 `#raw`，相对日期另有 `@rel`，货币另有 `#currency`。表格块的过滤、排序、分组编译成对逻辑表的一条 SELECT。`doc.query` 可联表，带 `tables` 时只暴露声明的别名。宏用 `manifest_table_ddl` 按 `field_id` 固定列名 | 逻辑表按表的定义生成：本体字段、派生列或整条 SELECT。下游不变 |
| `D/ui/table/RecordForm.tsx`、`RecordPanel.tsx`、`D/ui/canvas/QuickForm.tsx` | 按字段类型编辑，新建时收集草稿，常规编辑逐字段保存。快捷表单可指定询问列、默认值、定位与上传 | 新建、编辑、引用中新建和快捷入口复用同一份可安装的表单定义 |
| `D/ui/table/TableEditor.tsx`、`D/api/tableQuery.ts`、`A/core/src/filter.rs` | 表格块已有列、过滤、排序、分组和画布参数。个人排序可覆盖保存的排序 | 把这套配置做成可命名、可打包、可重绑的展示定义，明确固定条件与可调整条件 |
| `D/ui/formula.ts`、`A/core/src/value.rs`、`filter.rs`、`plan_table.rs` | 内核保存 `$formula`，桌面端按本行求值。过滤、排序、分组和 SQL 都把它当空值。可显式物化成普通值 | 整个删除，见 P0.4 |
| `D/offline/replicaSession.ts`、`replica.worker.ts`、`D/state/undo.ts`、`A/core/src/replica.rs` | 副本库是 SQLite（sqlite-wasm），存着与服务端同结构的已确认表。工作视图是已确认数据加重放的待提交操作，只在内存里。副本里的表格查询走 Rust 求值器（`filter::run_query`）。SQL 只能发到服务端，离线或有本地待提交修改时被拒绝。未发送操作可出队，已确认提交可用 `doc.undo` 补偿 | 副本也用 SQLite 查询并读到本地修改，重做保留必要的版本条件，见 P0.5 |
| `A/controls/cards.ts`、`D/ui/table/TableCards.tsx`、`CardContent.tsx`、`appearance.ts` | 普通卡显示标题和至多三列。已有 `config.card` 字段映射、预览和摘要、时间线、分组排布。另有地点、足迹专用的 `item_style` | 改进普通卡，允许作者选择单卡样式、按记录映射颜色和字体 |
| `D/ui/controls/schedule/photos.ts`、`D/ui/directory/photos.ts`、`P/make.ts` | 卡片可读本行 `thumbnail` 指向的图片，或从绑定目录取本次行程的关联图。`photos-d` 是目录，`plan.materials` 是普通对象引用。0.1.11 没有地点素材表 | 用普通表维护地点封面，行程表和地点表各用一个派生列取图，地点卡、总览和日页共用 |
| `D/ui/table/recordRefs.tsx`、`D/ui/controls/map/MapBody.tsx`、`PlaceDetail.tsx` | 引用选择器支持列表、搜索及先创建再回填。Map 已能点图新增、重设坐标和编辑地点，这些操作直接写表 | 表单可请求 Map 选已有记录或返回坐标草稿，取消时不产生写入 |

## 2. P0 · 表的本体与视图

本文用到的几个词：

- **表**：`buckyos.table-source` 实体，控件和 Agent 绑定的对象。
- **本体**：表自己的字段和记录。
- **视图**：表定义里的只读 SQL。有本体的表用它加派生列，没有本体的表用它产生全部的行。
- **逻辑表**：一张表对下游呈现的样子。表格块、`doc.query`、控件绑定读的都是它。
- **表格块**：`view.type = table` 的 Cell，只管怎么展示一张表。
- **展示定义**：可复用的表格块配置，见 E1。

### P0.1　一张表的两部分

| 形态 | 定义里有什么 | 行是什么 | 能做什么 |
| --- | --- | --- | --- |
| 只有本体 | 字段、记录 | 自己的记录 | 与现在相同 |
| 本体 + 视图 | 字段、记录，加若干派生列，每列一个 SQL 表达式 | 仍是自己的记录 | 本体字段照常编辑，派生列只读 |
| 只有视图 | 一条 SELECT 和声明的结果列 | 查询结果 | 只读，界面屏蔽写入功能，见 P0.2 |

- [ ] **视图定义放在表上。** 表的 payload 增加 `view`。`view.tables` 把局部别名绑定到别的表。有本体的表在 `view.columns` 里给每个派生列写一个表达式，没有本体的表写一条 `view.sql`。建议给 `data_mode` 增加取值 `view` 表示没有本体，`data_mode` 仍不可改，有本体和没有本体的表不互相转换。派生列和结果列都登记为表的字段，有 `field_id`、类型和可空性。表格块的格式不变，仍只存 `source_ref`、字段、过滤、排序、分组和 `config`。
- [ ] **有本体时视图只能加列。** 派生列是按本行求值的标量表达式，本行用保留别名 `self`。引擎逐个校验表达式（括号配平、只产生一列、只读已声明的表），再拼进本表的逻辑表。行由构造保证是自己的记录，不需要从 SQL 证明。自由 SELECT 只给没有本体的表。派生列由模板作者和 Agent 写在表定义里，本期不提供面向普通用户的编辑界面。
- [ ] **三种表生成同一种逻辑表。** 扩展 `A/core/src/sqlview.rs` 的 `logical_select`。只有本体的表不变。带派生列的表在本体列之后加上各表达式。没有本体的表以 `view.sql` 的结果为行，`_id` 取声明的行键，`_rev`、`_created_seq` 为空，`_record` 只带 `record_id` 和 `values`。`compile_view`、`doc.query`、表格块、`table_view`、Wish 输入和各控件的绑定都读这张逻辑表，不需要改。
- [ ] **表达式返回存储值。** 派生列和结果列的表达式返回声明类型的存储值：单选是选项 ID，引用是规范引用对象，日期是规范文本。显示列由引擎按现有的类型规则生成，过滤、排序和分组因此与本体字段一致。枚举列声明选项来源，可以自带选项，也可以沿用某张绑定表某个字段的选项。类型不符的值按空处理并给出诊断。
- [ ] **只允许一层依赖。** `view.tables` 只能绑定有本地记录的表。视图里读到的是那张表的本体部分，读不到它的派生列。没有本体的表、URL 表、表格块、`table_view` 和 `table_query` 都不能出现在视图里。保存、安装、重绑和执行时都检查，包括子查询。控件和 `doc.query` 是消费方，读到的是完整的逻辑表。
- [ ] **限定 SQL 的执行范围。** 复用 `A/store/src/sql.rs` 的受限执行（`execute_views`：只安装给定的逻辑表，其余表名一律不存在）和时间、行数、字节上限。只接受只读的单条查询或单个表达式。首版视图不带参数，画布参数和 `$viewer` 仍由表格块的过滤解析。依赖的表缺失或读者无权读时：没有本体的表整表报错并指出是哪张表，派生列为空并在诊断里指出。任何情况下都不能改查别的表。
- [ ] **SQL 里的列名稳定。** `view.tables.<别名>` 可带 `columns`（SQL 列名 → `field_id`），省略时列名取 `field_id`。按 `manifest_table_ddl` 的方式生成，字段改显示名、复制工作区都不影响 SQL。每个字段仍有显示列和 `#raw`，以及 `@rel`、`#currency`。依赖的字段被删或改型时，在保存和执行时报出具体的列。
- [ ] **结果的版本。** 逻辑表的版本由表定义的版本和各依赖表的 `content_rev` 决定，`SqlResult.read` 已经返回后者。其中任何一项变化，结果和分页游标就失效。

没有本体的表的例子：按地点统计到访次数。`place` 列是指向地点表的记录引用，`visits` 是数字。

```json
{
  "data_mode": "view",
  "view": {
    "tables": { "stops": { "entity_id": "plan" } },
    "row_key": ["place"],
    "sql": "SELECT min(\"place#raw\") AS place, COUNT(*) AS visits FROM stops WHERE stops.place IS NOT NULL GROUP BY stops.place"
  }
}
```

### P0.2　没有本体的表：只读，界面屏蔽写入

- [ ] **屏蔽做不了的功能。** 不提供行内编辑、加行、删行、批量写入、粘贴写入、手排、树和字段增删改。表格块照常支持选字段、过滤、排序、分组、列表和卡片。内核拒绝对这类表的所有 `table.*` 写操作。
- [ ] **经记录引用列回到原记录。** 结果列可以是记录引用，沿用现有类型和 `ref_table`。行和卡片的「打开」打开被引用的本体记录，用那张表的表单编辑，按那张表的权限校验。写入不经过视图，同一条记录出现在多行也不影响正确性。有多个引用列时，由展示定义指定打开哪一列。
- [ ] **新增要指明落到哪张本体表。** 展示定义可以声明新增目标和 `create_defaults`，目标必须是视图绑定的某张表，表单复用 E2。没有声明就不显示新增入口。
- [ ] **行键只用于界面。** 作者在 `view.row_key` 声明行键列，供分页、选择和滚动定位使用。行键重复时按行序区分，不报错。行键不是记录引用，不能用来写入。

带派生列的表不受本节限制。例如 E3.2 的行程表可以修改标题、改选地点，派生出来的地点地址和封面只读，要改就打开地点记录。

### P0.3　列表、卡片、表单与单元格扩展

- [ ] **默认两种显示模式。** 列表沿用 `grid`，卡片沿用 `cards`。作者可通过配置组合或开发并注册新模式，例如看板。切换模式复用同一张逻辑表的行、选择和权限。单卡样式、颜色、字体与封面字段见 E3.1–E3.2。
- [ ] **新增记录对话框可配置、可开发。** 普通表自动生成，允许按表或入口替换。复用 E2 的草稿、校验、确认和取消流程。即使必填字段未显示在列表里，新增时仍应收集或给出合法默认值。
- [ ] **单元格输入与显示可分别替换。** 例如地点用地图选择器输入，显示为点击可定位的链接。显示首版只做声明式配置，代码扩展用于编辑器和整块显示模式，避免虚拟列表里每格运行一段扩展代码。只读列也可跳转，跳转不获得写权限。列表、卡片和表单的字段绑定见 E1。

### P0.4　删除单元格公式

公式的设计推后。本期把现有实现整个删掉，内核里不再有这个概念。派生列只解决跨表取值和汇总这类视图需求，不是公式的替代。

- [ ] **内核不再接受 `$formula`。** 删除 `A/core/src/value.rs` 的 `is_formula`、`check_formula`，以及 `filter.rs`、`tree.rs`、`body.rs`、`plan_table.rs` 里对公式的特判。删除 `table.set_values` 的公式物化来源（`derived.program = "formula"`）。同步 `A/schemas/commit-request.schema.json` 和 `W/src/aiws_write.ts`。
- [ ] **桌面端删除公式的显示和入口。** 删除 `D/ui/formula.ts`，以及网格、卡片、单元格、记录面板和表单里的公式求值、公式输入和「物化」操作。
- [ ] **导入落成值。** `D/ui/import/copyTable.ts`、`officeReader.worker.ts`、`officeImport.ts` 遇到公式时写入文件里已算好的值，没有就留空。
- [ ] **存量数据按格式规则处理。** `$formula` 属于已发布的格式。升文档格式版本，更新 `src/kernel/node_updater/readers.toml`，在 aiworkspace 的 reader 里把存量公式格转成空值并带测试。旧模板包导入时同样处理。
- [ ] **清理测试和文档。** 删除或改写 `T/m5.spec.ts` 的公式物化、`T/table-import.spec.ts`、`A/core/tests/` 下 `standard`、`phase2`、`vectors`、`defaults` 里的公式用例和 `A/controls/tree_test.ts`。更新 `doc/zh_CN/aiworkspace.md`、`A/README.md` 和 Jarvis 的 `aiworkspace_template_dev/references/content.md`。

查询始终只读：刷新结果不产生写入，也不触发 Wish 程序列写入。

### P0.5　都跑 SQL：离线查询、合并与撤销重做

- [ ] **副本用 SQLite 查询。** 副本库里已经是与服务端同结构的已确认表（`D/offline/replica.worker.ts` 的 `CONFIRMED_TABLES`）。在 sqlite-wasm 上建同样的逻辑表，表格块、控件和 `sql()` 都走它。逻辑表的定义仍由 core（WASM）里的同一个编译器生成。
- [ ] **查得到本地修改。** 给 SQLite 加一层覆盖：把待提交操作改到的记录写进临时表，逻辑表读「已确认表中未被覆盖的行，加上覆盖层」。待提交列表变化时更新覆盖层。去掉 `replicaSession.sql()` 里有本地修改就拒绝的限制。离线缺数据时标明不可用并保留草稿，不能用只含已确认数据的旧结果冒充当前结果。
- [ ] **两端结果一致。** 在 sqlite-wasm 里注册 `aiws_label`、`aiws_labels`、`aiws_pick`、`aiws_dec_cmp`、`aiws_rel`、`aiws_rel_key`、`aiws_rel_cmp` 和排序规则 `aiws_dec`，实现取自 core。装上与服务端相同的只读限制。服务端 rusqlite 自带的 SQLite 与 `@sqlite.org/sqlite-wasm` 保持在同一版本线。同一批查询在两端跑，对照行、顺序和分组计数。
- [ ] **补齐副本缺的数据。** 副本没有 `commits` 表，`_created_by` 和 `_created_at` 取不到。同步这两列需要的数据，或在副本里明确标为不可用。
- [ ] **退役求值器。** 两端都走 SQL 后，把 `A/store/src/reads.rs` 和 WASM `query` 对 `filter::run_query` 的调用改成 SQL，再删除求值器和 `A/store/tests/sql.rs` 里两者的对照测试。URL 表仍走远端查询。
- [ ] **重做保留动作依赖。** `D/state/undo.ts` 的离线重做现在只保存 `operations`，`discardPending` 丢掉了 `preconditions`。同时保存并复核必要的 `preconditions`。依赖「当前地点是 X」的操作在地点变成 Y 后应冲突，单改标题无需因他人换图而冲突。
- [ ] **每次按最新可见数据重算。** 任一依赖表的数据、表定义、参数或权限变化时，让相关结果和分页游标失效，丢弃旧响应。重算结果、切换布局不产生数据历史。表的视图定义按表自身的版本整体修改和撤销，并发修改不自动拼接 SQL。
- [ ] **量性能。** 查询上限仍是 2 秒、5000 行、4 MiB。E3.2 的两个派生列在千行行程、千行素材下，服务端和手机副本都要在上限内，记录实测耗时。超时要有明确报错。

以下是现有行为，只做回归，不是新任务：

- 队列保存带稳定目标、版本条件和幂等键的操作，不保存查询结果。重连后先应用远端增量，再依序重放。
- 不同记录或同一行不同格可独立合并。同格即使被改回原值，旧 `expect.rev` 仍冲突。删行校验整行版本。
- 目标已删、字段改型、撤权或工作区 `epoch` 变化时停止受影响的写入，保留可安全恢复的冲突信息。多格或跨表的一次提交保持原子性。
- 未发送的操作可离线出队，重做时重新提交。发送中或结果未知时先按幂等键确认状态。已确认的提交用服务端 `doc.undo` 补偿。

验收时甲离线改行程标题，乙在线换共享封面。重连后两项都可见，甲撤销或重做标题，两次到访仍显示乙的新图。再测双方改同一标题，须提示冲突且不覆盖对方。

## 3. 内核和扩展各负责什么

| 层次 | 负责的决定 | 验收约束 |
| --- | --- | --- |
| 内核与服务 | 表的本体与视图、引用、参数求值、查询次序、写入校验、权限、版本和事务 | 同一输入经人工、Agent、SDK 提交，数据约束一致。内核不依赖模板名、布局或 UI 框架 |
| Table 宿主 | 解析扩展绑定，管理草稿、分页、虚拟列表、选择、焦点、提交、冲突与回退 | 切换显示模式时保留行键。表单和卡片无需自行加载整张表 |
| 模板包或独立扩展包 | 提供表定义（含视图）、展示定义、显示模式、单卡样式、记录表单、字段显示和输入。可只提供其中一项 | 用声明指定需要哪些字段和交互。表名、业务条件、文案与样式随包发布 |
| 完整控件 | 复杂跨表计算、连续流程及特殊空间交互 | Team Trip 的预订覆盖计算留在业务包，地图继续负责图钉、视口和选点 |

### E1　把扩展定义和表实例分开

- [ ] **各项定义独立组合。** 表的视图部分属于数据，随表走。展示定义保存表格块的字段、过滤、排序、分组和默认显示设置。显示模式接收分页结果，单卡样式接收一行，表单描述一条本体记录的新增和编辑。字段显示器负责格式化和点击动作，编辑器返回一个字段或一组关联字段的类型化草稿，例如经纬度。缺省部分用系统实现。
- [ ] **定义可复用，实例显式绑定。** 定义声明稳定标识、版本、可选的目标 `schema_id`、必需和可选的字段角色、类型、枚举或引用目标要求。角色都绑定表的 `field_id`，派生列和结果列也是字段，只是只读。普通表按角色匹配，无须注册新的标准 schema。重命名显示名、移动列、复制工作区后仍能解析。
- [ ] **统一单元格入口。** 例如 `place` 可在地图或列表里选择地点记录，显示时可点地点名在地图定位。核对 `D/ui/table/TableCell.tsx`、`D/ui/ValueEditor.tsx`、`D/ui/table/RecordForm.tsx` 和手机 `EditBar.tsx`，确保鼠标、键盘和触屏能分别触发跳转与编辑，不绕过字段类型和只读校验。
- [ ] **明确选择顺序。** 当前入口显式指定的定义优先，其次是当前表格块指定的定义、源表的显式默认值、兼容的系统默认值。直接从数据树进入也可使用表默认表单。安装新包只增加候选。多个匹配时由作者选择，禁止按安装顺序接管同类表。
- [ ] **把数据和展示分开保存。** 表定义数据（本体和视图），表格块的 `config.layout` 选择显示模式。定义与实例引用进入已有依赖解析、版本与导出机制。切换模式或更换表单不得改源数据、增列或复制记录。新增配置先在契约测试中明确写权限、引用重映射和旧端行为。

### E2　让一个 Input Dialog 覆盖新增和编辑

- [ ] **统一入口。** 从列表加行、卡片详情、快捷添加、引用选择器和 Map 地点详情进入时，传入目标本体表、操作类型、已有记录 ID、调用方允许的预填项和返回位置。写入目标是表格块绑定的表。绑定的是没有本体的表时，按 P0.2 取记录引用列指向的表或声明的新增目标。同一份表单可分别声明新增、编辑与只读详情所需字段。桌面弹窗或侧栏、手机全屏共用草稿。
- [ ] **声明常见表单行为。** 支持字段分组与顺序、说明、条件显示、联动选项、默认值、编辑器选择。复用日期、人员、枚举和记录引用控件。区分过滤中的 `$viewer`、`$param` 与快捷表单的 `$now` 默认值。已有值优先，新增时显式预填优先于表单默认值，最后使用字段默认值。不能从 `WHERE` 或过滤条件反推写入值。
- [ ] **把编辑交给草稿。** 自定义弹窗读原值和版本，只返回变更字段与校验结果。确认时宿主一次提交，取消、返回和预览零提交。保留原生网格和原有逐字段编辑方式。只提交实际修改的列，保留未展示列和自定义值。必填字段未提供编辑器或合法默认值时，提示并提供通用输入。
- [ ] **区分输入提示和数据规则。** 表单做即时反馈。所有写入入口必须遵守的约束放入可验证的数据契约。宿主复查类型、引用、只读和提交者限制，内核按当前身份校验。冲突保留草稿并显示对方改动，重试沿用幂等标识，显式保存的多字段修改可一次撤销。

### E3　让同一张表支持多种展示

- [ ] **共享查询语义。** 在逻辑表上组合固定过滤、已解析的画布条件和个人附加过滤，三者取交集。允许作者声明固定排序或仅提供默认排序。固定排序保留主次序，同值按稳定行键排序。个人设置可覆盖默认排序，按表格块隔离，可一键复原。过滤不提供访问控制。
- [ ] **先求值再分页。** 在同一数据版本、权限、参数和时区下，在线服务、本地副本、SDK 和 Agent 返回相同的行键、顺序和分组计数。覆盖空值、同值、相对日期、手排和树表。不能在截断的 `SqlResult` 上做二次筛选或统计。
- [ ] **扩展显示模式。** 扩展 `D/ui/table/model.ts` 的 `TableLayout` 和模式选择器。用一个按状态分列的只读看板验证可注册新模式。宿主负责分页、虚拟滚动、选择、键盘、无障碍和打开原记录。卡片只渲染单行，禁止每行创建 iframe 或自行查询其他表。缺少扩展时用列表展示同一张表。
- [ ] **支持另存、重绑和设为默认。** 另存复制的是展示定义，仍绑定同一张表。Map 等使用 `table_view` 的入口继续按 `cell_id` 消费表格块。切换列表、卡片和手机布局保留相同的行。编辑后记录移出当前过滤时提示并提供打开原记录的入口。

#### E3.1　让普通卡片好读，给作者一份可选的外观配置

后续任务见 [Card 配置与单卡 render 的取舍](aiws-table-card-renderer-todo.md)。先对照同一张卡片的首次开发和二次修改成本，再决定哪些布局需求值得增加配置项。

**先把无配置时的普通卡做好。** 标题突出，允许换行。下方按其余可见列的顺序显示最多三项非空信息，标签弱化，值对齐，保留 `0` 和 `false`。枚举沿用选项文字、颜色和图标，人员和引用沿用现有显示。无标题用「未命名」，无摘要、无图时收起对应区域。窄屏单列，宽屏按卡宽并排。用长标题、只有标题、空字段和放大字体检查留白与虚拟列表行高。

沿用 `config.layout = "cards"`。**`card.mode` 决定记录之间怎么排，`card.style` 决定一条记录长什么样。** 现有的 `summary`、`timeline`、`grouped` 都能搭配下列样式。同一组行程从左图右文切成上图下文时，日期标题、分组、共同项、折叠和行都不变。

| 单卡样式（拟新增） | 阅读顺序 | 适用场景 |
| --- | --- | --- |
| `compact` 简洁 | 时间与状态 → 标题 → 地点和简短摘要。纯文字，不请求封面 | 密集日程、订单 |
| `media` 图文 | 左侧 4∶3 小图，右侧标题、时间、地点和摘要。窄到影响阅读时先让文字占满一行 | 总览、多人分组 |
| `cover` 封面 | 顶部通栏 16∶9 裁切，下面独立排标题、状态和正文。文字不压在照片上 | 地点集、日页精选 |

**从字段到外观属性。** 复用 `A/controls/cards.ts` 的字段角色和 `D/ui/canvas/theme.ts` 的主题值。`style`、`appearance` 是 `config.card` 的可选扩展。字段映射里的 `field_id` 就是表的字段，包括派生列。

| 配置 | 可以绑定什么 | 影响哪里 |
| --- | --- | --- |
| `title`、`summary`、`status`、`place`、`location` | 当前表格块可见且类型匹配的 `field_id`，沿用 `CARD_FIELDS` | 标题、摘要、状态标签、地点引用与备用地点文字 |
| `date`、`time`、`period`、`group`、`common` | 前四项绑定字段，`common` 是分组字段的共同项值 | 日期、具体时间或备用时段、组标题和共同项 |
| `appearance.accent`、`primary`、`ink`、`card`、`border` | 主题颜色值，或绑定一个单选字段取其选项颜色 | 依次作用于时间等强调信息、链接与动作、正文、卡底、边线。状态标签默认沿用 `OptionDef.color/icon` |
| `appearance.heading`、`body`、`size` | 标题和正文字族取 `sans / serif / mono`，字号沿用主题范围 | 标题与正文分别排版，时间数字等宽对齐。字体不可用时回到系统字体 |
| `appearance.radius`、`spacing`、`shadow` | 主题允许范围内的数值 | 单卡圆角、内间距、阴影 |
| `thumbnail` | 本行的图片引用字段，包括 E3.2 的派生列 `place_cover` | 样式决定尺寸与裁切，卡片无需知道图片来自哪张表 |

- [ ] **每个外观属性都能给固定值或按记录取值。** 固定值如 `"heading": "serif"`。字体等非颜色属性用 `{ "field_id": "period", "cases": { "evening": "serif" }, "default": "sans" }`，首版按单选的 `option_id`、布尔的 `"true"/"false"` 或文本原值精确匹配。颜色属性用 `{ "field_id": "period" }` 取该选项自己的颜色，卡片配置里不写色值。空值、未命中先取 `default`，再继承当前主题。字段隐藏、失效或类型不符时停用该映射，其他属性仍生效。只接受属性允许的值，禁止把单元格内容直接当 CSS、脚本或字体地址。
- [ ] **保留继承和已有选择。** 沿用工作区、画布、命名样式 `config.look`、实例 `config.tokens` 的主题顺序，再对当前卡片应用 `appearance`。深浅色下正文对比度目标至少 4.5∶1，颜色不合格回退到可读配色。保留选中框、焦点和状态文字。旧 `card` 省略 `style` 时保持原图文行为。树表和已选的专用 `item_style` 保持原路径。
- [ ] **在现有「卡片设置」里完成配置。** 扩展 `CardSetup`，分别选择排布、样式、内容字段、外观和封面来源。可切换真实可读样本预览有图、无图和不同字段值，预览不写表。绑定时检查字段可见性和类型，必需的标题字段失效时回退普通卡。
- [ ] **分清保存范围。** 「本表默认」按 E1 共享一份卡片定义，列兼容且未指定卡片的表格块继承它。「仅当前表格块」在 Cell 的 `payload.config.card` 覆盖，清除后恢复继承。直接打开源表时的个人设置仍写 `pref.config`，不覆盖团队默认。共享默认值是待新增的契约，当前 `A/core/src/types.rs` 的 `validate_table_meta` 不接受源表 `payload.config`。

#### E3.2　用派生列把地点封面投影到行程

**Team Trip 按「行程 → 地点 → 地点素材表 → 封面图片」取图。** 例如 D2 上午和 D4 傍晚的两条行程，`plan.place` 都是 `recordRef("places", "east")`。用这个引用反查 `place_media.place`，找到用途为 `cover` 的素材行，读取它的 `image`。把这行的图片从「春日东山」换成「东山夜景」，两张卡片一起换图，各自的时间和字体不变。匹配用表 ID 和记录 ID，改名或重名都不影响结果。

由模板新增普通表 `place_media`。首列 `title` 为文本，`place` 是指向 `places` 的记录引用，`role` 是含 `cover` 选项的单选，`priority` 为数字，`image` 是 `ref_purpose: "image"` 的 `object_ref`，指向工作区图片资产 `buckyos.asset-ref`。无需给每条行程复制图片或增加可写的封面列。

**`plan` 表的视图部分草案。** 给 `plan` 登记两个只读字段：`place_address`（文本，可空）和 `place_cover`（`ref_purpose: "image"` 的 `object_ref`，可空）。`self.place` 的显示列是行程引用的地点记录 ID，可以直接和 `l._id`、`m.place` 比较。保存时先校验这几个字段的 `ref_table` 都指向同一张地点表。`#raw` 读取选项 ID 或规范引用，避免把显示文字、图片路径当成存储值。

```json
{
  "view": {
    "tables": {
      "places": { "entity_id": "places" },
      "media": { "entity_id": "place_media" }
    },
    "columns": {
      "place_address": "(SELECT l.address FROM places AS l WHERE l._id = self.place)",
      "place_cover": "(SELECT m.\"image#raw\" FROM media AS m WHERE m.place = self.place AND m.\"role#raw\" = 'cover' AND m.\"image#raw\" IS NOT NULL ORDER BY m.priority DESC NULLS LAST, m._id ASC LIMIT 1)"
    }
  }
}
```

`places` 表同样登记一个 `cover` 派生列，表达式把条件换成 `m.place = self._id`。

**日页表格块的配置片段。** 表格块仍绑定 `plan`，原有的日期过滤、参数和其他绑定都不变，只改卡片配置。总览另选 `date` 字段并把 `style` 设为 `media`。

```json
{
  "config": {
    "layout": "cards",
    "card": {
      "mode": "grouped", "group": "group", "common": "共同", "style": "cover",
      "title": "title", "time": "time", "period": "period", "place": "place",
      "location": "location_text", "summary": "note", "action": "open",
      "thumbnail": "place_cover",
      "appearance": {
        "accent": { "field_id": "period" },
        "heading": { "field_id": "period", "cases": { "evening": "serif" }, "default": "sans" },
        "radius": 14
      }
    }
  }
}
```

- [ ] **一条行程始终占一行。** 行是 `plan` 自己的记录，派生列不会让行变多或变少。标量子查询为每条行程只选一张图：优先级高的在前，空值最后，同分按素材记录 ID 升序。无地点或无素材时该列为空，行程照常显示。
- [ ] **图片读不到就收起图片区。** 首版不在查询里按可读性换下一张图。选中的图片不可读、已删除、离线缺缓存或加载失败时，收起图片区，保留正文。`place_cover` 为空时回到 V06 的关联照片，旧卡未指定封面列时保留原目录配图行为。
- [ ] **按需加载。** `compact` 不请求图片。其余样式只为可见行按引用去重取缩略图，加载后重新测量卡高，保持滚动位置。换地点、改优先级、换图、撤权时按 P0.5 刷新，预览和打印同样处理。卡片配置只绑定字段，不定义第二套跨表查询规则。
- [ ] **模板声明数据来源。** 在 `P/make.ts` 建 `place_media` 表，给 `plan` 和 `places` 加视图部分和派生列字段。选图表达式在两张表上各写一份，因为一层依赖不允许 `plan` 读 `places` 的派生列。总览、日页和地点卡的表格块只改卡片配置，`P/src/pages.js` 生成日页时不带任何查询。克隆时重映射 `view.tables` 的表引用和资产引用，别名和 SQL 不变。普通表已有图片字段时只配 `"style": "cover", "thumbnail": "poster"` 即可。

### E4　用两份定义试做「餐厅」

下面的表单与展示定义可分别复用。餐厅是 `places` 表上的一个展示定义：固定过滤限定餐厅范围，`sorts` 固定显示顺序，新增时的预填由 `create_defaults` 声明。它绑定的是有本体的表，可以直接编辑，不需要 SQL。

```json
{
  "form": {
    "id": "place-edit",
    "schema_id": "buckyos.place@1",
    "fields": [
      "title", "category", "address",
      { "editor": "map-point", "fields": { "lat": "lat", "lon": "lon" } },
      "note", "url"
    ]
  },
  "display": {
    "id": "restaurants",
    "schema_id": "buckyos.place@1",
    "filter": { "op": "cmp", "field_id": "category", "operator": "eq", "value": "food" },
    "sorts": [{ "field_id": "title", "direction": "asc" }],
    "fixed": ["filter", "sorts"],
    "config": {
      "layout": "cards",
      "card": {
        "mode": "summary", "style": "compact", "title": "title",
        "summary": "address", "status": "category", "action": "open",
        "appearance": { "heading": "serif", "primary": "#227767" }
      }
    },
    "form": "place-edit",
    "create_defaults": { "category": "food" }
  }
}
```

- [ ] 将这套定义绑定到 `places`。先验证类别可用值包含 `food`，再提供餐厅入口。从此入口新增时预填餐厅，从「全部地点」复用同一表单时不预填。修改类别后保留原记录，餐厅展示自动移除这一项。
- [ ] 用一张字段 ID 不同的普通场馆表做第二个样例。把上述示例中可复用的字段组和卡片抽成按角色匹配的定义，分别绑定两张表，为场馆指定自己的过滤和分类。声明了必需 `schema_id` 的定义只能绑定匹配的表。仅缺少可选字段时隐藏对应区域，必需角色缺失时指出具体绑定。
- [ ] 用 P0.1 的到访统计表做第三个样例，验证没有本体的表：卡片显示地点和次数，「打开」进入地点记录，界面没有任何写入入口。

## 4. 地点录入与 Map 的双向交互

### E5　让输入框能向控件请求一个值

把「打开选择器、预览、确认、返回」作为宿主提供的交互。通用表单只认识输入和返回值的类型。Map 提供选取地点记录与地理坐标两种能力，后续人员、文件和关联记录可遵循同一套取消与返回约定。

| 从哪里进入 | 地图交互 | 返回及提交 |
| --- | --- | --- |
| 行程中的地点、起点、终点 | 在列表搜索或点已有图钉。选项限定到字段声明的目标表，可切换列表和地图 | 返回表 ID 和记录 ID，宿主生成标准引用。只改发起字段，原地点不变 |
| 地点表的新建或编辑弹窗 | 以原坐标居中，可点图、移动临时图钉、手填坐标或按需定位 | 返回一对坐标到草稿。点「使用此位置」只关闭选点界面，点「保存地点」才提交 |
| 行程引用中找不到地点 | 点地图空白处，选择「在这里新建」，填写名称，可补地址和分类 | 先返回新地点草稿。保存行程时一起创建地点和引用，取消行程不留孤立地点 |
| Map 上新增或编辑 | 点空白处预填坐标，点已有图钉进入详情，再打开与 Table 相同的表单 | 地图作为发起方时，保存后刷新原图钉与相关表格，回到原视口 |
| 地点卡片或行程卡片 | 「在地图查看」定位并高亮原记录，「导航」继续用现有导航能力 | 浏览不修改坐标、行程日期、顺序或其他成员的状态 |

- [ ] **一次请求只返回给原草稿。** 约定请求 ID、来源字段、预期结果类型、可选来源表、初值与目标控件引用。按显式绑定打开可用 Map。没有已放置的地图时复用同一地图渲染与选点能力临时打开，不能偷偷新增画布、表或 Block。关闭、切页、草稿被替换时忽略迟到结果。
- [ ] **多表与过滤。** Map 支持绑定多张地点表。引用字段只接受自己 `ref_table` 里的记录，按表 ID 和记录 ID 区分同名地点。选点时允许查看目标表里尚未排入行程的候选地点，仍受调用方明确限定的候选范围与读取权限约束。临时选择状态不改原地图的日期、路线、缩放和筛选。新增前明确目标表，不能误写第一张绑定表。
- [ ] **区分更换地点和修改共享地点。** 行程改选其他图钉只换引用。「移动这个地点」需有更新权限并提示其他引用也会看到变化。若只想改变这次安排，提供新建并改选的路径。重复到访以行程记录分别定位，地点表保持一份。禁止把行程的 D0 写成地点表的 `day = 0`，该列现有限制为 1–366。
- [ ] **成对编辑经纬度。** 沿用 WGS 84，纬度范围 −90 到 90，经度范围 −180 到 180，零值有效。现有内核分别检查两列。新表单一次设置或清除两列，保留不含坐标的地点，旧的单边坐标提示补全且不落针。编辑中任一列发生并发修改时，整对坐标提示冲突。保留 `ext` 和额外字段。
- [ ] **定位与失败处理。** 仅在用户点「使用当前位置」后请求设备定位。拒绝授权、无瓦片、断网时仍能按名称和地址选择、手填或稍后补点。地址文本和地图坐标可独立存在，首版不依赖地理编码服务。保留地图署名，选点操作不启动位置共享。
- [ ] **桌面和手机。** 桌面允许表单与地图并排。手机全屏选点，系统返回先取消本次选择，恢复原表单的未填完内容、滚动位置和焦点。测试反复进出、旋转屏幕、平移与点击区分，确保点选不会同时触发地图原有的新增或改点操作。

### E6　守住写入边界

从行程里「新建地点」时，用户显式发起一次独立的地点新增操作。地点表单有自己的目标本体与权限检查，确认后可和行程合并提交。行程表里派生出来的地点地址和封面始终只读。

- [ ] `A/core/src/plan_table.rs` 的 `check_record_reference` 与 `A/core/src/tree.rs` 的 `check_records` 已支持在同一提交内创建记录并引用。对引用中新建，先分配稳定记录 ID，将地点的 `table.insert_records` 与父表的插入或 `table.set_values` 放入一次 `doc.commit`。失败时两表都不变，重试不重复建点，撤销不删除用户选中的已有地点。
- [ ] 复用 `A/controls/map.ts` 的坐标换算、`MapBody.tsx` 的点选及 `recordRefs.tsx` 的记录选择器。将现有「选中立即写入」与「仅返回草稿」路径明确分开。地点选择结果只包含已授权、当前请求需要的值，扩展不能指定任意父窗口、表或提交身份。
- [ ] 分别验证地点可读、可新增、可更新和父表可写。可读不可改的地点仍能被有权编辑行程的人引用。只准新增的成员不能移动已有图钉。确认前撤权、删除地点、修改字段类型或引用目标时，提交失败并保留可安全恢复的草稿。卸载控件或切换工作区后清掉过期请求。

## 5. 扩展包、交付顺序与回归

### E7　让模板作者和 Agent 走同一套机制

- [ ] 在 `A/schemas/`、`A/store/src/ext.rs`、`A/store/src/template.rs` 和 `D/ui/extensions/` 核对现有定义、依赖与事件机制。优先声明式表单和卡片。确实要执行代码时，复用隔离与信任机制，输入扩展只接收显式给出的值、字段约束和必要上下文，返回草稿补丁或受限动作。不要把完整工作区写接口默认交给输入控件。
- [ ] 定义可在一个包里组合，也能按需单独发布。验证导出带齐表定义（含视图部分的 SQL 和表绑定）、展示定义、显示模式、表单、卡片、字段显示器、编辑器和素材。安装时检查版本、摘要及来源类型，克隆时重映射实体引用，保持 SQL 里的别名不变。包升级可预览，实例显式升级。缺少样式时回退普通卡片，缺少编辑器时保留安全的原生编辑或只读提示，失效的视图定义必须提示修复。
- [ ] SDK、CLI 和 Agent 可列出兼容定义、读取角色与字段映射、读写表的视图定义并预览结果、创建绑定和检查错误，业务数据仍可直接用标准表操作写入。同步 `sdk/zh_CN/app-aiws-extension.md`、`doc/zh_CN/aiworkspace.md`、`doc/zh_CN/aiws-for-code-agents.md` 及 Jarvis 的 `aiworkspace_template_dev`、`aiworkspace_run` 手册。
- [ ] **集中处理格式变更。** 本 TODO 改到的已发布格式有四处：表的 payload 新增 `view` 且 `data_mode` 新增取值；字段新增派生列和结果列的登记；删除 `$formula` 值；表格块 `config.card` 新增 `style`、`appearance`。展示定义、表单定义和模板包里对应的内容是新增格式。按仓库规则升文档格式版本（现为 `FORMAT_VERSION = "1.2"`、`FORMAT_PARAMS = "1.3"`），更新 `readers.toml` 的 aiworkspace 条目，提供从上一正式版转换的代码和旧版本读取测试。

### E8　按用户可操作的结果验收

| 批次 | 交付 | 通过条件 |
| --- | --- | --- |
| **1 · P0 内核** | P0.1、P0.2、P0.4、P0.5 | 只有本体的表行为不变。带派生列的表可编辑本体字段。没有本体的表只读，可经引用列打开原记录。视图引用视图被拒绝。公式已删除，存量数据可读。副本离线查询读到本地修改，合并、撤销重做通过下列用例 |
| **1 · P0 控件** | P0.3、E1–E4 的列表、卡片、模式扩展、表单和字段交互 | 普通表可配置并替换新增对话框、输入和显示。注册看板后切换三种模式保持行键，卡片可调样式和字段映射，固定过滤和排序跨页稳定 |
| 2 · 地点与地图 | E5–E6 的标准地点表和引用字段 | 从表单选点、换点、取消，从地图开表单，以及嵌套新建全部通过。两条行程引用同一地点，另一天的安排不随改选一起变化 |
| 3 · Team Trip 实测 | 用真实包的 `places`、`plan`、`bookings` 和新增的 `place_media` 验证 E3.2、E7 | 一份行程表单配「按天」「餐饮」「需预订」展示。总览、日页和地点卡共用封面。订单表单和状态卡片处理单条订单。跨表核对仍由 `journey` 完成。无需增加旅行专用宿主代码 |
| 4 · 复用与升级 | 同一份宿主安装活动报名样例 | 把餐厅换为场馆，日程换为场次。不同字段 ID、多个地点表、旧包、克隆、导入、打印、撤权和离线重入均有明确结果 |

E3.1 的卡片样式和 E5–E6 的地图选点不依赖 P0 内核，可以和批次 1 并行。

- [ ] **P0 表与查询。** 旧表打开后行数、列和顺序不变。分别测试带派生列的表（E3.2）、没有本体的到访统计表、派生列表达式多出一列或夹带第二条语句、视图绑定没有本体的表或 URL 表、视图读别的表的派生列、对没有本体的表提交写操作、导入后把绑定换成没有本体的表。对非法定义报出具体位置，确认无写入。
- [ ] **P0 公式删除。** 提交 `$formula` 值被拒绝。带公式格的旧工作区和旧模板包升级后可读，公式格为空。表格导入的公式落成值。界面没有公式输入和物化入口。
- [ ] **P0 两端一致与协作。** 同一批查询在服务端和副本对照行、顺序和分组计数。按 P0.5 验证离线重开、有本地修改时的查询、不同格合并、同格冲突、批量回滚、断线重试、未发送与已确认操作的撤销重做。让编辑中的记录移出过滤或更换绑定，检查原记录 ID、提交次数和冲突草稿。
- [ ] **卡片视觉回归。** 在手机 320、390 宽和桌面上对照普通卡、三种样式以及深浅主题。将上午行程改为傍晚，卡片的强调色从上午选项的颜色变为傍晚选项的颜色，标题由无衬线变为衬线，地点封面不变。深色卡验证对比度回退。切换样式、隐藏可选列、清除个人设置后检查分组、选择、滚动位置和原记录 ID。
- [ ] **封面回归。** 两次到访东山共用一个图片引用。再放一个同名异 ID 的地点，确保不串图。让候选跨页、优先级相同、首图不可读，再换图、撤权和删除最后一张图。检查行数与分页、另一成员看到的结果、取图请求数、无图时的卡高和打开的原记录。全程不回写行程。
- [ ] 对照 [Table 网格](aiws-table-grid-interaction-todo.md)、[树形表](aiws-tree-table-todo.md)、[基础控件 B1–B5、B14、B19–B22](aiws-base-controls-mechanism-todo.md)、[视觉 V04–V06](aiws-base-controls-visual-todo.md) 和 [Team Trip 分层验收](aiws-team-trip-layering-acceptance.md)。补测空表、同名地点、无坐标、坐标为零、失效引用、千行分页、树表、只读外部表和受专用写入规则保护的足迹表。桌面与手机对照检查，记录操作前后的 ID、行数、提交次数和可见结果。
- [ ] 扩展现有测试并新增覆盖上述交互的浏览器用例。下列命令为回归入口，新增用例随实现补入。普通环境与实际 PIKG 分两次运行，按实际构建版本设置 `AIWS_E2E_PIKG` 与 `AIWS_E2E_PACKAGE_VERSION` 后再跑旅行专项。

在 `buckyos/src/` 下运行。

```sh
cargo test -p aiworkspace-core --test standard --test bindings --test params --test tree --test planner
cargo test -p aiworkspace-store --test sql --test tree_sql --test packages --test kernel --test collab --test replica --test wish
deno test --no-config --allow-read frame/aiworkspace/controls/cards_test.ts frame/aiworkspace/controls/map_test.ts
```

在 `buckyos/src/frame/desktop/` 下运行。打包脚本先复制源目录，再生成临时包。

```sh
pnpm run check
unset AIWS_E2E_PIKG AIWS_E2E_PACKAGE_VERSION AIWS_MANUAL_PIKG AIWS_MANUAL_VERSION
pnpm exec playwright test --config=playwright.aiworkspace.config.ts m5.spec.ts collab.spec.ts offline.spec.ts offline-v16.spec.ts offline-v17.spec.ts
pnpm exec playwright test --config=playwright.aiworkspace.config.ts table.spec.ts table-tree.spec.ts reading.spec.ts directory-photos.spec.ts quick-form.spec.ts map.spec.ts params.spec.ts extensions.spec.ts
package_version=$(node -p "require('../../tools/buckyos-agent/aiws-packages/team-trip/app.json').version")
package_file=$(python3 tests/aiworkspace/pack-trip.py "$(mktemp -d)" --version "$package_version")
AIWS_E2E_PIKG="$package_file" AIWS_E2E_PACKAGE_VERSION="$package_version" pnpm exec playwright test --config=playwright.aiworkspace.config.ts team-trip.spec.ts
```

**完成标准**　每张表对下游都是同一种逻辑表，视图只直接依赖别的表的本体，写入只落到本体记录。服务端和副本跑同一套 SQL，离线编辑遵守同一套冲突与撤销规则。内核里不再有单元格公式。增加「餐厅」展示、替换地点输入弹窗、调整卡片布局均只改扩展定义和绑定。地图与 Table 往返使用同一份地点记录。第二个业务包能够复用这些能力，AIWS 宿主构建产物保持不变。

## 6. 待 owner 确认

正文已按下列草案写，实施不必等答复。答复不同再改对应条目。

- **Q1　没有本体的表怎么标记。** 草案：`data_mode` 增加取值 `view`，且不可与 `embedded` 互转（P0.1）。
- **Q2　派生列依赖的表读者无权读时怎么办。** 草案：该列为空并给出诊断，表的其余部分照常可用。没有本体的表则整表报错（P0.1）。
- **Q3　`doc.query` 读到什么。** 草案：读到完整的逻辑表，含派生列，也能读没有本体的表。只有表定义里的视图受一层依赖限制（P0.1）。
- **Q4　存量公式格升级后是什么。** 草案：转成空值，不保留表达式（P0.4）。
- **Q5　单元格显示能不能用代码扩展。** 草案：首版只做声明式，代码扩展限于编辑器和整块显示模式（P0.3）。
- **Q6　按记录选色的写法。** 草案：颜色只取单选选项自己的颜色，卡片配置里不写色值。原稿是在 `cases` 里写十六进制色值（E3.1）。
- **Q7　`place_cover` 为空时显示什么。** 草案：回到 V06 的关联照片，也就是本次到访的照片（E3.2）。
