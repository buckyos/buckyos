# AI Workspace 团队旅游模板 TODO

0.1.9 之后的分层修正见 [将 Team Trip 业务移回模板包](aiws-team-trip-layering-todo.md)。本清单保留 TR00–TR12 的业务需求与验收场景。

后续进展 · 0.1.8 的实现与验证见[验收记录](aiws-team-trip-acceptance.md)。对照墨西哥、京都原型及当前 DV 后的阅读排版和模板素材任务见[基础控件改进 TODO](aiws-base-controls-visual-todo.md)。

2026-12-13 · 给接手 `team-trip` 的 Codeagent。已核对实现并试建现有模板，以下功能任务均待实施。核对基线为 `buckyos@edf5457fb`、`buckyos-websdk@399538e`，预装包 `0.1.3`。

依据 [原始设计详录与开发实施指南](AI_Workspace_团队旅游模板_原始设计详录与开发实施指南.md)（下称《指南》）和 [优化设计](AI_Workspace_团队旅游模板优化设计.md)。画布分工、默认入口、悬浮控件和 Agent 的用法采用本轮用户描述。文中的新增 ID、字段与交互默认值是实施建议，已有接口在现状表中单列。

**先用一顿午餐验证整条流程。** 甲在电脑的筹备页写入 D1 午餐，打开默认的行程 Overview，在大地图和 Plan 表里看到同一项。乙在手机左下角切到 D1，点图钉找午餐。甲让 Agent 生成 Day 1，丁从手机在午餐下发起讨论，甲从 Notes 看到同一条结论。回程后再共创回忆页。前半段用一条记录就能联调，最后用《指南》§14.3 的六人旅行验收。

## 1. 打开这趟旅行会看到什么

新建后只有五张常驻画布。**平时从工作区入口打开行程 Overview，切换日期留在当前页，打开 Day 才进入当天文档。** 回忆页从收尾任务创建，确认设为首页后再替换默认入口。下表是建议的导航顺序，默认页与排序分别设置。

| 画布 | 建议的实体和布局 | 电脑上的主要操作 | 手机上的主要操作 |
| --- | --- | --- | --- |
| 筹备 | `page-prep` · 自由 | 组织者摊开 Plan、地点、预订、任务树、日历、素材，选中对象请 Agent 补计划 | 选一个 Block 全屏处理，返回原画布 |
| 行程 Overview（默认） | 沿用 `page-itinerary` · 自由 | 大地图占主要区域，旁边是 Plan 表，顶部悬浮查看条。地图外放少量相关便签、照片 | 默认地图铺满可用区，左下角悬浮查看条，单击切到同一张 Plan 表的卡片视图 |
| 预订 | 沿用 `page-bookings` · 自由 | 从需要预订的行程查缺口、订单、办理人和复核项 | 主列表全屏，点开某一项看办理状态和获授权的凭证 |
| Notes | 沿用 `page-tips` · 建议流式 | 保留团队 Tips，集中看便签、投票、回复、结论 | 先看结论与导航，点头像或详情展开讨论 |
| 照片 | 沿用 `page-photos` · 自由 | 同一目录的全部素材、精选墙、旅行护照和章库 | 照片 Block 全屏，能上传、评分、按地点浏览，能切回护照 |
| Day 0 … Day X | `trip-day-<n>` · 按需生成的流式画布 | 组织者通常借助 Agent 发布某日或连续几日，按需链接已有 Block | 纵向滚动读当前安排、下一站、分组路线和临时变更，能补内容 |
| 回忆页 | `page-memory` · 结束后创建的自由画布 | 多人选片、放视频、文字和声音，确认封面与首页 | 直接看精选内容和播放视频，可回到原行程 |

地图不再单列 Places 页。地点表留在筹备，地图与行程表共同服务 Overview。日历和 Todo 都可以从筹备直接进入。Day 不预建一排空页，也不按天建表。用户可以继续添加自己的画布和 Block。

## 2. 接手顺序与可复用成果

路径以 `buckyos/` 为起点。下文用 [P](../src/tools/buckyos-agent/aiws-packages/team-trip/) 表示 `src/tools/buckyos-agent/aiws-packages/team-trip/`，[A](../src/frame/aiworkspace/) 表示 `src/frame/aiworkspace/`，[D](../src/frame/desktop/src/app/aiworkspace/) 表示 `src/frame/desktop/src/app/aiworkspace/`，`W/` 表示同级仓库 `../buckyos-websdk/`。

| 批次 | 任务与依赖 | 这一批结束时可以演示什么 |
| --- | --- | --- |
| 1 · 创建与排程 | TR00 → TR01 → TR02 | 未定出发日、没有模型也能建工作区，筹备写一条，Overview 表里能读到 |
| 2 · 途中查行程 | TR03 → TR04 与 TR05 并行，汇合到 TR06 | 大地图、Plan 与悬浮查看条联动，实测电脑和手机 |
| 3 · 准备与同行 | TR07、TR08 可在第 1 批后并行。TR10 完成照片和足迹关联，再同 TR08 汇合到 TR09 | 在电脑分工并生成 Day，手机上改集合地点、拍照、盖章 |
| 4 · 收尾与发行 | TR11 → TR12 | 从封面进入回忆页，重装和旧工作区回归通过 |

多人开发时由一人统一合入 `P/make.ts` 和生成物。**TR12 的协议、打包和重生成步骤随各批一起做**，尤其是 TR05 首次写 viewport 和 TR06 首次带扩展控件时。通用控件只解释声明、字段映射和引用。旅行的日序、候选、推荐、入口位置与提示词放在模板及其控件中，避免按包名、画布标题或固定实体 ID 判断业务。

| 已拆分任务 | 在代码中确认的能力 | 本次还差什么 |
| --- | --- | --- |
| [场景模板 S15](aiws-scene-template-schema-todo.md)、[同行者登录](aiws-group-did-login-todo.md) | `P/make.ts` 的 `DATA`、`PAGES`、`operations()`、`exportTemplate()`，向导将成员、住宿、偏好绑定到 `companions/places/tips`。3 个 xllm 许愿格按需产出草稿 | 重组五页、允许未知 D0、明确默认页。许愿格当前不会直接写 Plan 或建 Day |
| [基础控件 B1–B8、B14–B15](aiws-base-controls-mechanism-todo.md)、[地图 T18–T20](site-group-trip-story-todo.md) | `A/controls/map.ts` 和 `D/ui/controls/map/MapBody.tsx` 已有图钉、瓦片、路线、导航、个人 Day。表格已有筛选、记录引用、人员和卡片 | 地图现在按地点自身的 `day/date` 分组。Plan、按行程投影、页面级个人筛选尚需接入。基础 TODO 中的 `buckyos.plan@1` 和通用参数条仍是建议 |
| [悬浮 Block](aiws-floating-block-todo.md) | `placement.viewport` 支持四角、偏移、宽高和 toolbar 层级。[trip-days 样例](../src/frame/aiworkspace/examples/floating-block/README.md)只切换本控件按钮 | 接真实数据与当前页过滤，增加分设备定位及单个主体全屏。现有白名单没有 table、directory |
| [树表](aiws-tree-table-todo.md)、[待办与日历 §9–10](aiws-todo-calendar-todo.md) | `A/core/src/reldate.rs`、`W/src/aiws_reldate.ts`、`aiws_schedule.ts` 已支持相对日、基准日引用、父子任务、负责人、相对事件 | 旧模板未配好树、负责人和基准日。Q7 明确将行程到日历的投影留给本次 |
| [便签](aiws-sticky-note-todo.md) | `D/ui/notes/` 的便签 v2 已有多处展示、记录锚点、回复、投票、结论和地点导航 | 配好 Notes 与 Day 的放置关系，扩展目前只有发帖的快捷入口 |
| [目录](aiws-directory-control-todo.md)、[照片墙 §9](aiws-directory-photos-todo.md)、[足迹](aiws-footprint-todo.md) | `photos-d`、`stamps-d`、`footprints` 已绑定共享目录、精选墙、护照与时间线。已有上传、评分、手工关联和 `table.put_footprint` | 把原指向 `itinerary-events` 的关联改接 Plan，补相对日期推断与跨页预览，保留现有授权 |
| [工作区设置 B23、日页 B24](aiws-base-controls-mechanism-todo.md) | `D/ui/cover/cover.ts` 已有根 `config.cover`。当前 `WorkspaceShell.tsx` 优先 `surface:active`，否则首个可读页。CLI 已能按指定 ID 建流式页 | 补共享默认画布、标签、Day 生成与回忆收尾。不能仅靠调换页序 |

### TR00　把当前包变成可复现的起点

- [ ] **先跑现有包，再加新版的验收。** 用 `src/tools/finish_agent_tools_copy.py` 的 `_bundle`、`pack_aiws` 在临时目录打包，经独立服务 `--preinstalled <dir>` 加载。沿用 `A/server/tests/scene.rs::the_team_trip_package_makes_a_usable_workspace` 的真实安装测试。给 `src/frame/desktop/tests/aiworkspace/start-backend.mjs` 接同一临时包，新增 `team-trip.spec.ts`。现有 `scene.spec.ts` 在测试里手工造了简化模板，应保留作通用向导回归。
- [ ] **准备两类数据。** 空白新旅行只填目的地和成员。另用测试脚本向新实例写《指南》T1 的 I0–I9、P1–P4、G1–G2 和六位成员，固定 `Asia/Tokyo` 与可控时钟。样例不进正式模板。记录实际 workspace、surface、cell、source 和 record ID，复测时还原干净样例。

本次实测基线（使用工作区已有的 debug 二进制和临时数据目录）。不传 `dates` 返回 `TEMPLATE_DATA_INVALID`，指向 `/dates`。带日期创建两次得到不同工作区，各有 `page-itinerary / page-places / page-bookings / page-tips / page-photos` 五个 flow、七张表、三个许愿格和零次运行。以下验收均指新版目标。

## 3. 先打通一张表和五个入口

### TR01　确定 Plan、D0 和引用关系 · 依赖 TR00

- [ ] **在模板中新增一张普通 TableSource `plan`。** 这是本轮建议的 Plan table。用已有字段类型和显式映射先实现。[标准表](../src/frame/aiworkspace/schemas/standard-tables.md)中的 `calendar@1` 要求定时事件有开始时间或全天事件有日期，难以表达“待安排”和单独一个“上午”。`A/core/src/standard.rs` 会拒绝未注册的 `buckyos.*`。保留 `itinerary-events` 给独立日历事件，投影行程时不往里面复制记录。

| 数据归属 | 建议最小字段和关系 | 写入约束 |
| --- | --- | --- |
| `trip` 唯一摘要行 | 目的地、出发日、结束日、行程参考时区 | 向导只初始化一次。后续人和 Agent 都读写实例，`template_data` 保留创建时的输入 |
| `plan` 的一行 | `title`、`date`（date 类型，相对值 `D0`、`D1`，空为待安排）、`period`、`time`（可空的当地 HH:MM）、`duration_min`、`order`、`kind` | 用 `record_id` 作身份。允许只写标题或“D1 上午”。按相对日、时段及当地时间、手工顺序、ID 稳定排序。日期已定时可显示公历日期 |
| 行程地点和参与人 | `place` 引用 `places` 行，`location_text` 兜底。交通可有起终点、换乘和两端时区。另有 `audience`、`members`（多人）、`route` | 明确全团、指定人、待定。无账号者保留显示名。地点分类与自定义标签属于地点，到访顺序和日期属于 Plan |
| 候选和办理 | `choice` 指向候选组，组内 `selected` 至多引用一个 Plan 行。另存收费方式、办理方式、备注和资料引用 | 未决或备选可查看。按组的选择格及版本提交，禁止两个最终项。并行的三组行程各自有效。报价未知不能当作免费 |
| 独立事实 | `bookings`、费用、`todos`、`tips`、便签、`photos-d`、`footprints` | 各自生命周期独立。行程从 D1 移到 D2 只改变排期，原 ID、订单、任务、讨论、已拍素材及足迹保持可追溯 |

- [ ] **落实字段和变更规则。** 用 `object_ref` + `ref_purpose: "record"` + `ref_table`，值带 `table_record` 选择器。先建被引用的表，环形关系在建完两表后补字段。移出候选组或删除已选项时同一提交解除原选择。变更用 `table.set_values` 的格版本 `expect`，冲突重读并保留用户输入。共享同一来源的多个表格 Cell 可以有不同列、筛选和顺序。
- [ ] **旅期未定也能建。** 只改 [team-trip/v0 草案](../publish/schemas/team-trip/v0.json) 的 `dates` 必填性，保留目的地和成员必填。填写时校验起止日期，补测结束日早于出发日的输入。不要放宽共享的 `date-range`。同步 `A/store/src/scene.rs`、`D/ui/shell/sceneData.ts`、`sceneWizard.tsx`、`W/src/aiws_scene.ts` 及其用例。向导跳过时省略整个字段。无日期标题不留分隔符，日期改动后读实时值。
- [ ] **只存一份 D0。** 建议沿用 `trip/summary.start_date` 的 ISO 文本，未填视为未知，用日期编辑器和输入校验。现有 `template.rs::Fill` 把缺失指针替成空串，不能把含占位符的文本直接塞进 date 列。Plan、Todo、事件表的 `payload.base_date` 共用下列引用。照片控件 `config.base_date` 用另一种现有写法 `{entity_id:"trip",record_id:"summary",field_id:"start_date"}`。将参考时区明确展示给组织者，设置时同步各表声明和照片查询，避免不同设备各取本机日期。

```json
{
  "ref": {
    "entity_id": "trip",
    "selector": { "kind": "table_cell", "record_id": "summary", "field_id": "start_date" }
  },
  "tz": "Asia/Tokyo"
}
```

- [ ] **验收 A01–A05、A09。** D0 为空也能查出 D1 的 I2–I7 六行。D0 从 2027-03-24 改到 26 日，I2 从 25 日上午变为 27 日上午，I0 仍为 09:15。按当地日历加天，覆盖跨月、夏令时、夜间跨时区交通。重复设置没有重复事件或复核任务。24 日已出票的订单与 25 日真实足迹都不动。

### TR02　重排模板并设定首页 · 依赖 TR01

- [ ] 修改 [生成器](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 的 `PAGES` 和 `operations()`，按 §1 成对建立 Surface 与 `surface_content`。把 `places`、Plan 和筹备资料集中放好，`places-map` 移到 Overview，保留住宿、偏好、组绑定及三个手动许愿入口。每个自由画布的主体写实际坐标和尺寸，首次适配能同时看到地图与表。给筹备和 Overview 各放一个同源 Plan Cell，桌面筹备用全列，Overview 只露出同行者常用列。用模板样式统一地点分类、候选与已定状态的标识。地图和表格配套使用图标与文字，手机上也能分辨。
- [ ] 补根 `config.default_surface` 与 `config.tags`（拟新增），初始化为 Overview 和“旅游”。沿用 `D/state/settings.ts` 按属性版本写入，根配置要求 `manage`。在 `D/ui/shell/WorkspaceShell.tsx` 只于进入工作区时解析一次。显式画布、Block、记录或批注链接优先，其次是可读的指定首页，再回退个人上次可读页及首个可读页。进入默认页用画布模式。页内切换、返回、刷新和其他成员在线时，不能反复拉回首页。无此配置的工作区沿用原逻辑。
- [ ] **验收。** 从模板建两趟旅行，确认都只有五页且打开 Overview。在一份里改名、重排筹备、修改 Plan，另一份和模板原件不变。检查 `doc.outline`、`doc.read`、`acl.query`、`proc.list`，确认同行者、无账号成员、资料与权限落位。无模型也能编辑和查看。

## 4. 行程 Overview 和手机上的自由画布

### TR03　让当前页的 Block 共用本人的查看条件 · 依赖 TR01

- [ ] **只做本模板用得上的画布参数。** 参考 B1–B3。在 Surface 声明参数和默认值，消费方显式绑定，先打通 Day，再接成员、路线、标签。声明随模板保存，修改声明检查 `structure`。查看值保存在当前用户、工作区、画布范围内，复用 `store.userState`，例如 `surface:<id>/params`。当前选中行、展开状态和滚动位置留在会话。Day 页固定自己的日序。
- [ ] **统一取值。** Day 选项为全部、D0…DX、待安排。X 取已排最大日序和“结束日减出发日”的较大者，忽略未知值。两者均未知时先提供全部、D0 和待安排。三天旅行显示 D0 至 D2，中间的空日也可选。判定 D0 时不能用真假值。日期已知就同时显示当地日期。全部去掉本层条件，待安排匹配空排期。用户从日历点具体日期时按旅行时区转相对日。只看某人时保留全团项目。
- [ ] **让各控件消费同一份条件。** 在 `D/ui/table/TableEditor.tsx::useTableData`、`D/api/tableQuery.ts` 和 `D/ui/controls/data/{records,viewState}.ts` 之间分离三层条件。已保存的 Cell 视图、页面条件、控件临时筛选求交后再分页。页面条件不得进入保存视图、共享配置或源记录。控件自己的临时条件只作用于自己。地图、照片和讨论如何解释当前日见 TR04、TR09、TR10。
- [ ] **处理跨表条件。** 地点标签在 `places`，先按可读范围取命中的地点，再用记录引用筛 Plan。成员条件为“全团或包含此人”。`A/core/src/filter.rs` 处理单表条件，跨表可走已有 SQL 投影。不能只过滤表格已加载的一页。空集合返回零行，数据超出查询上限时不能把截断的集合当成完整路线。
- [ ] **校验与失效。** 在发起查询前按登录者权限解析引用，使用已有条件编译器生成有效过滤值。不能把尚未支持的 `$param` 原样塞给表格。改日、改地点、改 D0、撤权时使旧结果失效。切日重置分页与选中，迟到的旧请求丢弃。没有匹配、正在加载、引用失效和无权读取要分开显示，不能错误展示全程。
- [ ] **验收 A02、A06。** 甲从 D1 连切到 D2，故意让 D1 后返回。甲最后只看到 D2，乙与另一个工作区保持原样。切回筹备仍见全程和全程预算。记录移日后旧日减少、新日增加，刷新仍保留本人的选择。“清除”恢复模板默认，服务端无共享内容提交。

### TR04　大地图与 Plan 表双向定位 · 依赖 TR03

- [ ] **给现有地图增加可选的行程来源。** 从 `A/controls/{map,contracts}.ts`、`D/ui/controls/data/binding.ts`、`D/ui/controls/map/{MapBody,PlaceDetail}.tsx` 接入。保留 `places`、`footprints`，拟增加 `stops` 指向 Plan，映射日期、时段、顺序、地点、路线和选择状态。先从当前可见的行程得到到访序列，再按地点聚合图钉。没有此绑定的地图继续使用原 `dayGroups`。
- [ ] **处理原有 Day 的差异。** `places.day` 取 1…366，原 `filterOf` 不认 0 且找不到分组时回到全部。行程模式直接采用 TR03 的 Day，隐藏或同步地图内部重复的 Day 切换。切勿将 D0 写作 `places.day=0`，也不为每次到访复制地点。可选的未安排推荐点单独标识。
- [ ] **双向选择只定位。** 点表行让地图聚焦该点，点图钉展开各次到访，再定位到具体表行。沿用 `D/ui/controls/data/focus.ts` 的按记录定位思路，为表格补齐跨分页定位。目标被个人筛选隐藏时提示清除条件。手机上切换主体后高亮同一项。无坐标项仍在表中，允许补位置。导航按已选项、路线和访问顺序组织，保留复访，未决候选不串入已定路线。
- [ ] **地图内外分清坐标。** 沿用现有交互地图和导航。地点显示日期、时段、分类图标和自定义标签。绑定地点的便签、照片预览采用地点引用与局部偏移。拖贴纸只改偏移，地图外独立资料留在画布坐标。平移、双指缩放和退出地图交互后拖画布均可操作。瓦片不可用时保留行程和地点列表。
- [ ] **验收 A02、A03、A07、A08。** D1 六行，P1 一颗图钉可选 I2 和 I7，I4 只有文字。I3 移至 D2 后 D1 五行、D2 三行，P2 随动。三条并行路线并存。勾选 I8 后 I9 仍可找回。缩至 25% 再放大、重开，贴纸未漂移，地理坐标未改。

### TR05　扩展条件浮动和全屏承载 · 可与 TR03 并行

**同一个 Block 保留桌面的世界坐标，只在符合条件时改用视口布局。** 模板声明何时浮动和占多大区域，宿主提供实际可用尺寸、焦点和退回操作，具体内容由 Block 自己适配。建议先沿用应用已有的 `phone` 判定，不另设机型表。

| 模板中的 Block | 电脑 | 手机 | 退出或切换 |
| --- | --- | --- | --- |
| 行程查看条 | 顶部，避开系统工具栏 | 左下角，避开安全区和“+” | 选日期、查当前项时仍在，离开 Overview 消失 |
| 大地图 | 自由画布内 | Overview 默认全屏主体 | 切 Plan 保留镜头、日期与选中行 |
| Plan、预订列表、照片墙 | 各自原位置 | 选中或按所在页默认设置占满可用区 | 返回上一个主体或整张画布。未命中条件时恢复原布局 |

- [ ] **扩展现有定位规则。** 在 `A/controls/{placement,viewport}.ts` 给 `placement.viewport` 拟定可选的设备条件、设备位置覆盖和填满可用区的规则。覆盖三种结果，原位、角落悬浮、全屏。原四角配置行为不变。同步 `A/core/src/plan.rs::check_viewport`、`check_viewport_edges`、`A/controls/core.json`、`A/fixtures/viewport/allowed.json` 和 `W/src/aiws_write.ts`。补 table、directory 准入，保留直系子块、锁、版本、跨边界连线限制。把配置接到 `ViewportFields`，模板和作者都能设置。
- [ ] **只挂载一次。** `D/ui/canvas/{useFloating.ts,FloatingBlocks.tsx,CanvasView.tsx,layout.ts,flowOps.ts}` 共用一个“当前是否浮动”的计算。现有布局遇到 viewport 就排除，须改为只排除已生效的 Block。同步处理 Fit、命中、深链、键盘、流式顺序、隐藏恢复和对象列表。设备切换、旋转、软键盘出现、临时全屏都不提交 `tree.place`。明确打印和演示的原位内容与工具条排除规则。
- [ ] **一个全屏主体，浮条保持可触达。** 沿用 `useSafeArea`、`arrangeViewport`、`visualViewport` 和 toolbar 优先级。全屏使用工具栏以下的可用区，给浮条和“+”留内边距，不能被避让算法挤成小窗。返回键先关详情，再退出全屏，恢复原选中、滚动和焦点。处理多个候选、目标被删除、权限撤销及切换时未保存的草稿。
- [ ] **Block 自己适配。** 地图用 `DataFlow` 接收 `phone/size`，支持手势、底部详情和地点列表。表格用 `StandardTableEditor` 的 `size="fullscreen"` 并传 `cellId`，手机默认卡片。目录沿用 `DirectoryEditor` 的全屏和原 Cell 配置。`D/ui/phone/ExpandView.tsx` 可复用返回和标题处理，它当前打开表格只传 source，直接套用会丢筛选。切换布局不增加编辑权限。
- [ ] **验收 M01–M03（本 TODO 新增）。** M01 用 1440×900、390×844、320 像素窄屏和横屏测上表。M02 在 D1 选 I7，地图、Plan、详情间往返，打开键盘再旋转，验证单份 DOM、无穿透、末项能滚到。M03 回桌面核对原坐标、旋转和过滤，测试老悬浮样例、未配置的普通页面、只读账号、打印及撤销。

### TR06　把悬浮查看条做成真正的行程入口 · 依赖 TR02–05

- [ ] **以模板控件实现。** 从 `A/examples/floating-block/controls/trip-days/` 取布局参考，在 P 内维护正式控件，绑定当前实例的摘要、Plan 和地点。替换写死的日期、演示输入框。日期过多时横滑或选日期，折叠态始终显示当前筛选和“当前行程”。日期切换留在 Overview，另设“打开 Day N”，没有日页时给有权限者创建入口。
- [ ] **分开数据绑定和定位目标。** `A/core/src/types.rs::normalize_bindings` 校验数据源类型。`bindings` 不能直接填表格 Cell 或地图容器 ID。查看已保存的表视图可用 `{entity_id:"plan", selector:{kind:"table_view",cell_id:"<Overview 表格 ID>"}}`，另叠加 TR03 的本人条件。地图和表格的定位目标由宿主从当前页的显式配置解析，验证目标归属和可读性。
- [ ] **接通宿主。** 样例里的 HTML 和 `aiws.userState` 只有 Block 自身状态。建议复用声明事件与宿主回传配置，在 `D/ui/extensions/{events,bridge}.ts` 补受限的个人视图操作，只允许作用于所在画布声明的参数和已绑定的可读目标。同步检查 `A/core/src/types.rs` 的 handler 白名单、类型、描述和 SDK。查看者可用，设计模式沿用原选择语义。禁止借事件向其他成员写状态或改主表。
- [ ] **定义“当前行程”。** 点击后按旅行时区取今天并定位本人参与的已选安排，展示当前、下一项、集合地点、最新结论和导航。多项重叠时列出路线供选择。精确起止或开始加预计时长可判定计划时间段。只有时段时显示原词，未知时长只标最近一项或下一项。旅行前后、D0 未定、无安排时给明确提示和最近可看日，不假设已到达。手动翻看其他日期时不被定时刷新抢走。
- [ ] **验收 O01。** 预置一张 Day 2 测试页。固定东京时间 3 月 25 日 14:50，D0 是 24 日，点“当前行程”看到下一项 I7、15:00、P1，能在表与图定位。切 D2 后仍在当前画布，点击“打开 Day 2”才跳转。读者无写权限也能操作。检查真正安装的包，不能只演示样例控件。

## 5. 组织者在电脑前准备，同行者在路上使用

### TR07　筹备、预订与 Agent 协作 · 依赖 TR01–02

- [ ] **让筹备可直接操作。** 第一屏放旅行摘要和设置 D0、Plan 全表、地点及“请 Agent 帮忙”。周边放订单缺口和比价、预算与实际、任务树、日历、攻略资料和共享素材入口。开放手工增删、排序、改列和添加个人 Block。按权限复用预订页的相同来源。筹备时即可从文字地点起步，补坐标后原行能定位。
- [ ] **配好待办模板。** 对照 `W/src/aiws_schedule.ts::standardTableOp` 补 `todos` 的 `parent`、`tree`、多人 `assignee`，显式加 `skipped` 和状态外观。预置买票、订房、手动设置 D0、复核、整理素材和最后的“完成旅行回忆页”。买票拆分经办人、成员核对、比价、付款前确认、保存凭证，订房拆分日期、人数、房间和结果。父子状态独立，转交保留已办范围，可给子任务设 D-3。
- [ ] **日历是真实事件、待办、行程的合并视图。** 在 `A/controls/{schedule,contracts}.ts` 和 `D/ui/controls/calendar/{model.ts,CalendarBody.tsx,PendingList.tsx}` 保留原 `events`、`todo`，补可选的 `plans` 绑定及字段映射。复用相对日期算法。已确定的时刻进时间网格，只有时段的放当天列表，D0 未知按相对日显示，未安排单列。未决候选不占多份确认时间。点击投影定位原行，若支持拖改则按原 ID 写回 Plan，不能误用事件编辑器另建一行。
- [ ] **预订按需求找缺口。** 从需要预订的 Plan 行出发，连同零订单、部分办理、已订、已取消、待复核一起展示。订单存实际服务时间、状态、经办人和覆盖成员，关系表支持一项多单、一单多晚。以方案版本记录确认，关键内容变化后提示重新核对。费用按订单或独立费用 ID 和币种去重，分开报价、预算和实付。修改 D0 前显示受影响的订单、已发 Day 与相对期限，确认后只移动计划，对失配订单幂等提示负责人复核。
- [ ] **核对授权。** 现有 `@companions` 在根上有广泛读写及导出权。公共表仅保存协作所需的状态，不把证件、完整确认码、私密票据或可直达的私链写进 `bookings.confirmation/url/note`、提示词或 Day。需要原件时独立设置受限表或目录，检查继承、转交和撤权后的实际访问。如果做不到隔离，只记录核对进度。按真实 capability 控制各操作，成员筛选不改变权限。
- [ ] **给组织者可改的提示词。** 将现有行程、餐厅、清单许愿格安置在筹备页。沿用 `D/ui/jarvis/{open.ts,context.ts,JarvisPanel.tsx}`，增加带选区和日期的可编辑草稿或复制提示词。区分“生成建议”和“按确认的范围写入”。Agent 先读当前工作区、角色对应的源 ID、现有行和权限，按 ID 增量更新，回读并给出链接与未完成项。无 Agent、访客、受限会话仍可在权限范围内手工处理。

建议随模板提供以下示例，用户可改成自己的路线和偏好。

> 参考团队偏好和已填酒店，把 D1 上午分成赏樱、展览和商店街三条线，午餐留两家备选，15:00 全团会合。先列要新增的地点和计划，保留原有条目，未核实的位置只写文字。

> 检查哪些行程还没订齐。按负责人列出缺口，把机票核对交给乙，酒店交给丙。只列核对状态，保留已办成员和票面日期。

> 发布 Day 1，按路线展示当天行程。午餐下面引用 Notes 的讨论，给酒店放预订入口，河边放照片预览。已经有当天页面就打开它，保留大家补写的段落。

- [ ] **验收 B07–B09。** 六人只出票四人，转交后剩余两人清晰可查。两晚六人同一订单实付 60,000 日元只计一次。勾完付款不自动设置 D0。普通成员通过详情、直接 URL、缩略图、搜索、导出、Agent 上下文都读不到受限凭证。

### TR08　Agent 按需创建 Day 0–Day X · 依赖 TR01–02

- [ ] **建立可重复执行的建页步骤。** 从筹备选择一天或一段日期，或从 Overview 的当前日打开。提供“请 Agent 生成”和手工创建空白日页两条路径。两者共用工作区内稳定的日页 ID 和内容目录，先查已存在的日页，核对类型、归属和日序。未定 D0 可以预览相对日并保存草稿，有日期再显示日历标题。改 D0 或标题都不能换页。返回成功的 Day 链接，批量失败逐日可重试。
- [ ] **选择现有写入路径。** `W/cli/modules/aiws.ts` 的 `new --canvas --id` 默认创建 flow，`add --id` 能追加固定 ID 的富文本。结构化视图通过 SDK 构造 `entity.create` 并走 `doc.commit`。并发冲突后重读同 ID，确认是同一日页再继续。标识冲突、已删除或无权限要提示，不能偷偷另建。页面与初始视图尽量一次提交，分步中断只补缺少的托管块。

下面的 CLI 片段只演示在已有实例中创建 Day 1 和一个指向预订 Block 的跳转。先从大纲核对 `bookings-1`，将 `WS` 设为该实例 ID。正式实现还需下面的实时视图和引用。

```sh
buckyos aiws new /surfaces --canvas --id trip-day-1 --title "Day 1" --workspace "$WS"
buckyos aiws add trip-day-1 --text "[查看预订](entity:bookings-1)" --id trip-day-1-booking --workspace "$WS"
```

- [ ] **用合适的链接。** 复用 `D/links.ts`、`D/ui/shell/WorkspaceShell.tsx::openEntity/renderCell` 和 `W/src/aiws_write.ts`。先分清跳转、引用显示和同源视图。禁止从整份 workspace 模板再次实例化 Day，`ext.add_from_template` 仅接受可追加的类别，随画布导出的源数据也会复制和重映。若用画布模板，只带空布局，再绑定当前实例的源。

| 当天想看到的内容 | 应写入 Day 页 | 源内容变化时 |
| --- | --- | --- |
| 当天的计划、候选、并行路线 | 一组引用同一 `plan` 的 table Cell，固定 `D<n>` 条件，按时段或路线组织，为午餐留插入位置 | 行程实时更新，跨日移动后跟随目标日，固定过滤不受 Overview 影响 |
| 预订、地图、资料的入口 | 用 `object_link` 或带目标画布、Block 和记录 ID 的链接。需要内嵌可读 Cell 才用 `object_embed`，它是强引用，地图容器不能直接 embed | 点击定位原对象。删除、撤权时显示不可用，不缓存私有正文 |
| 午餐讨论、照片 | 新放一个 note Cell 指向同一 annotation，或同源 directory Cell 按地点或行程筛选。只在有关的段落放置 | 各处共用回复、结论和原件。删除 Day 上的放置不删除源 |
| 组织者说明、成员的现场补充 | 独立富文本或媒体 Block，保留作者、手工顺序及留言 | 用户自己的内容不被再次生成覆盖 |

- [ ] **刷新边界。** 建议首版用《基础控件》B24 的活视图。再次打开默认复用，新增引用按来源、锚点和操作 ID 去重。源行移动后保留人工补充和手动放置的卡片，提示原项已改日。手工删掉的块不自动复活。若 Agent 需要更新可编辑文案，按《指南》§16.3 比较上次生成、本地内容、新建议，冲突给人选择。没有安全合并能力时仅列差异，禁用整页覆盖。改计划须显式按版本写回。
- [ ] **验收 B01–B03。** 两人同时发起生成 D1，最终同一个 Surface、一套控件。乙补一句“靠桥集合”，丙插入讨论。甲改 I7 时间、再生成并重连，实时行更新，人工内容、作者、ID、排序、回复均在。对可改稿模拟同一字段双改，保留两值或待选差异。手机首次打开定位当前或下一项，手动滚动后不抢焦点。

### TR09　一个“+”和同一场讨论 · 依赖 TR08、TR10

- [ ] 在 `D/ui/canvas/CanvasView.tsx` 衔接 `toolbar.zones.quick`。当前只取 `action === 'note'`，扩成按配置和权限排序的上传照片或视频、添加足迹、发起讨论。Overview 和 Day 都能触达，复用已有上传队列、足迹表单和发帖草稿。带入当前实例、日序、行程、地点供人修正。各入口独立判断权限，不用 `canComment` 一起拦掉上传。未配置的工作区保留原行为。
- [ ] Notes 保留 `tips` 里的静态偏好。沿用 `saveNoteDraft`、`placeNote`、`D/ui/notes/{model.ts,Card.tsx,Discussion.tsx}`。新帖放 Notes，关于午餐的帖以 `recordTarget` 关联对应 Plan 行，前一晚发帖也跟随目标行。允许把同一帖放到 Day 或图钉附近。折叠时优先显示最新结论和参与头像。按原作者和权限规则写 `resolution`，地点按钮读最新 `resolution.ref`。
- [ ] **验收 B04–B06。** 丁从手机发“中午吃啥”，Notes 与 Day 展示同一 M1，两组分别回复。丁把结论改成“12:30 车站东口集合”，两个入口都导航到 P4，点正文仍能看到讨论。移除 Day 的引用，Notes 与回复保留。另点“采用到计划”才由有权者选 I6，处理冲突并提示复核，不联动付款、取消或改签。

### TR10　一次上传，多处看见 · 依赖 TR01–04

- [ ] **接好真实来源。** 保持一个共享 `photos-d` 存团队照片和视频，`stamps-d` 只放章，`footprints` 保留独立表及护照、时间线。改 `P/make.ts` 中 `footprints.item.ref_table` 与 `photos.bindings.items`，都指向本实例的 Plan。保留 `place → places`。检查 `D/ui/table/FootprintPanel.tsx`、`D/ui/controls/data/LinkedFootprints.tsx` 的来源校验，确保从 Plan、地图和日历投影能找到同一足迹。
- [ ] **按事实关联。** `A/server/src/photos.rs::Context::enrich` 现按地点及 `date/start_date/start` 原文匹配，补相对日解析。按手工关联、本人可验证足迹、地点与当地拍摄时间唯一匹配的顺序处理。P1 同日两次访问且缺时刻时只归到地点。更正关联后旧位置移除，保留原拍摄时间。计划日期改动不能改写已确认的实际日期或位置。
- [ ] **只在已绑定的视图联动。** `D/ui/directory/DirectoryEditor.tsx` 已传 `config.params`，`dir.query` 已接受 `$param`、`$viewer`。注入 TR03 当前日，与各自预设求交。按明确的行程关联或当地拍摄日查询，未关联素材可在“全部／待整理”找回。建议地图每处露出 1–2 张、行程每项 2–3 张。照片页保留当前每处 8 张的可配置精选墙，按地点、设备、上传者、拍摄日、我的评分、团队平均分筛选。复用 `photos.ts::keep/fill` 保留手选和带便签的照片。
- [ ] **复用写入与授权。** `D/ui/directory/uploads.ts::UploadQueue` 接相机、相册、视频和重试。确认原件与目录成员均可读回才显示已保存，重试或其他人重复上传按现有内容身份去重。盖章由本人确认，复用 `table.put_footprint`，同次访问的到达和离开用同一 `visit_id`。不从行程或相片推断成员到场。位置、拍摄、录音不可用时提供手选、文字或现有文件。保留照片目录、章库和足迹表各自的 ACL。
- [ ] **验收 C01–C06。** 断网和丢失成功响应后重试只有一份原件。次日上传的 D1 照片在前一天可见，关联 I7 后不再出现在 I2。甲在 P1 从 09:40 到 11:25 显示 105 分钟，下午单次盖章无时长，乙无足迹。《指南》§17.5 的严格大于 4 分得到个人 A、C 和团队 B、C，未评分不进平均，墙的总分排序另算。P2 仅两张达标时显示缺口。

### TR11　旅行结束后共创回忆页 · 依赖 TR02、TR07、TR08、TR10

- [ ] **收尾分成“创建”和“设为首页”。** 旅行结束由有权成员从末项 Todo 明确发起。沿用 TR08 的稳定身份与并发处理，创建或继续同一张 `page-memory`。不因日历过了结束日自动建页。创建后可邀请成员共同编排，未确认前默认仍进 Overview。
- [ ] **保存最终选择。** 先按实际足迹和手选地点给出候选，每处建议 3–5 张。把确认的素材引用、顺序、文字、印章、录音、成员短片和团队视频排进独立 Block。重新选片先比较差异。评分变化、墙自动填充、Agent 重跑不改成稿。图片和视频都能在手机打开，原件删除或撤权后显示不可用并允许替换。沿用模板样式、便签外观与标签图形，字体不可用时仍可读。
- [ ] **完善重访入口。** 管理者选择对所有根设置读者可见的封面，确认“旅游”标签和默认回忆页。沿用 `config.cover` 的独立资产权限，不能用受限原图或缓存预览。检查 `ws.list`、`ws.get_info`、`D/api/types.ts`、`D/ui/WorkspaceList.tsx` 和 `D/ui/home/{model.ts,Filters.tsx}`，让另一成员可以按标签点封面进入。无管理权时保留共创成果，提示有权者完成设置。逐项回读，部分失败只重试未成功项，成功后再完成收尾 Todo。
- [ ] **验收 C07、C08。** 两人并发发起只生成一页。乙补录音，丙放两个视频，改评分再打开仍保持原布局。另一位成员从“旅游”打开直达回忆页，旧的 Day 深链仍直达那一天，能返回 Overview、预订、Notes 和完整素材。回忆页被删或不可读时有可读的回退入口。

## 6. 发行与验收

### TR12　完成包、兼容和真实路径回归 · 汇合 TR00–11

- [ ] **从源文件生成。** `P/make.ts` 当前用协议 1.2，`A/core/src/plan.rs::viewport_write` 对已有浮动要求 1.3。改为与实际服务能力一致。TR06 若走 HTML 控件，先 `ext.build`，把定义 ID 绑到查看条。当前 `exportTemplate()` 遇到 controls 非空就抛错，清单还写死空数组。按 `ext.export_template` 返回的依赖用 `ext.export` 带齐控件、文件、digest 与 `host_api`，检查安装后的信任状态和普通读者交互。只移除断言会得到缺控件的包。按 §1 同步模板描述、向导和空态说明。
- [ ] **检查版本与引用。** 现有协议 1.3、文档格式 1.2、模板清单 7、业务 schema v0 和包版本各自独立。条件浮动等新字段要核对 `A/core/src/{model,materialize,plan,types}.rs`、`A/schemas/`、W、CLI、WASM、离线回放、导入和打印。按 [仓库规则](../AGENTS.md) 判定已发布格式和版本升级，涉及持久格式时同步 reader 与迁移测试。改 map/calendar 对外契约时同步 `D/ui/controls/{map,calendar}/definition.tsx` 和 `A/controls/contracts.ts` 的版本并重建控件目录。业务 schema 先保留 v0 草案。
- [ ] **验证新旧实例。** 真实包重装、从模板新建两份、克隆、导出再导入，逐一核对 `source_ref`、`bindings`、`ref_table`、基准日、快捷动作目标、默认画布和 ACL。特别查 `A/store/src/template.rs::remap` 的 ID 键集合，自定义字符串不会自动跟着变。主模板不能预带团员、私有订单、评分、足迹、挂载或上传记录。新版安装不自动改写旧工作区。仅在确有迁移需求时按《指南》§20.1、D05 在副本上跑两次，验证旧链接、金额和访问范围。
- [ ] **同步实际交付物。** 运行生成器后核对 `app.json` 版本高于原包，提交 `aiws-manifest.json`、`templates/` 及需要的控件文件。打包脚本只对临时副本执行，它会删除被打包的源目录。用 `buckyos pikg info` 检查产物。同步 `A/server/tests/scene.rs` 的旧五页、摘要、ACL、绑定与零次运行断言，检查 `src/tools/tests/test_finish_agent_tools_copy.py` 的清单假设，保留隐私断言。
- [ ] **让下一位 Agent 会用。** 检查 `src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/` 下的 `SKILL.md` 和 `references/{content,controls,sharing}.md`，补未定日期、写 Plan、按需建日页与安全引用的可运行示例。检查 `aiworkspace_run` 手册、`doc/zh_CN/{aiworkspace,aiws-for-code-agents}.md`、`sdk/zh_CN/app-aiws-extension.md`、中英文界面文案。记录改动或无需改动的依据。

### 执行检查

命令从各段指定的目录执行，先确认 `deno` 在 PATH 中。保证 Desktop 使用本轮验证的 SDK，WASM 与服务来自同一份内核。改生成器以后先生成再跑真实包断言。仅在开发工作树中执行生成步骤。

```sh
# 在 buckyos/src 下
deno run -A frame/aiworkspace/controls/tools/build_catalog.ts
cargo build -p aiworkspace
bash frame/aiworkspace/wasm/build.sh
deno run -A tools/buckyos-agent/aiws-packages/team-trip/make.ts --bin "$PWD/target/debug/aiworkspace"
uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
deno test --no-config --allow-read --allow-env=MINDMAP_REGEN frame/aiworkspace/controls/
cargo test -p aiworkspace-core --test standard --test reldate --test connector --test bindings
cargo test -p aiworkspace-store --test scene --test packages --test footprint --test acl
cargo test -p aiworkspace --test scene --test directory --test home
```

如设置了 `CARGO_TARGET_DIR`，将 `--bin` 指向本次构建的实际产物。

```sh
# 在 buckyos-websdk 下，涉及 SDK 或 CLI 时
pnpm exec jest --runInBand tests/aiws_scene.test.ts tests/aiws_schedule.test.ts tests/aiws_reldate.test.ts tests/aiws_write.test.ts
pnpm run test:cli
pnpm run build
```

```sh
# 在 buckyos/src/frame/desktop 下，team-trip.spec.ts 为 TR00 新增
pnpm run check
pnpm exec playwright test --config=playwright.aiworkspace.config.ts team-trip.spec.ts
pnpm exec playwright test --config=playwright.aiworkspace.config.ts \
  scene.spec.ts floating-block.spec.ts map.spec.ts table.spec.ts calendar-relative.spec.ts \
  todo-subtasks.spec.ts table-tree.spec.ts sticky-note.spec.ts flow.spec.ts jarvis.spec.ts \
  directory-companions.spec.ts directory-photos.spec.ts footprint.spec.ts cover.spec.ts phone.spec.ts
```

**最终演示**用同一趟 T1 走完，另开一份空白实例检查隔离。每次勾选任务附上改动入口、用例号、实际命令、结果和未验证项。把以下四段的截图或录屏与对应 ID、记录计数一起留作验收证据。

| 场景 | 应当交出的证据 |
| --- | --- |
| 电脑筹备 → 默认 Overview | 空 D0 建成、日期平移、同一 Plan 行出现在表、图和日历，真实订单时间保持不变 |
| 两人同时看不同日 | 桌面顶部与手机左下角各一张截图，切页前后查询结果及无共享写入的记录，手机全屏和退回 |
| Agent 发布 Day → 临时换餐厅 | 真实 Agent 返回的日页链接、重跑复用的 ID、保留的人工段落、同一张便签和最新导航地点 |
| 拍照盖章 → 回家重访 | 一份原件、多处预览、本人足迹、回忆页稳定选片、另一账号从封面重新进入，受限附件读取失败 |

**本轮边界。** 团队内协作、视频放置与播放、回忆页首页切换属于本次。自动剪辑服务（C09）、二级模板发布与公开招募（D01–D04 中相应部分）、个人 Profile、跨旅行发现和年度足迹保留为后续方向。真实 Agent、真机拍摄或跨 Zone 登录没有跑到时逐项标未验证。

**编写本文时的验证。** 现有代码的打包脚本单测 8 项、`A/controls/` 的 Deno 测试 51 项通过，临时服务试建结果见 TR00。未修改模板或业务代码，未执行新版端到端、真实 Agent 或真机验收。
