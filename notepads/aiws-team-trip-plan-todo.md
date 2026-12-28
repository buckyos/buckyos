# Team Trip 改进 TODO · 按天编排行程、按路线看地图、按活动打卡

2026-12-14 · 待实施。基线为 `buckyos@99b28f1b0`、`buckyos-websdk@a3c4142`、[Team Trip 0.1.12](../src/tools/buckyos-agent/aiws-packages/team-trip/app.json)。下文的新增字段名、交互默认值和优先级是实施建议。原[模板 TODO](aiws-team-trip-template-todo.md) 中按时刻优先排序、用文本区分路线和分组的部分，以本轮需求为准。

**一张 Plan 树表保存活动及其先后顺序。旅游路线保存查询条件，地图和行程列表展示同一批活动。** 调整时刻可以触发冲突提示和预订复核，不能改变活动顺序。无论有没有路线活动、时间是否合理，都能继续编排、保存和分享计划。

## 1. 用一天走通三个入口

在筹备画布录入 D1，先不填出发日。下例只有晚餐有预约时间。每个方括号都是一条独立的 PlanItem，箭头表示顺序。

```text
全团  [青旅 · 起床]
甲组      → [步行 · 青旅到公园] → [中央公园 · 游览 90 分钟]
乙组      → [博物馆 · 参观 2 小时]
全团  → [湖畔餐厅 · 18:00 晚餐] → [返程 · 乘车] → [青旅 · 睡觉]
```

- 筹备时把公园的入口设在南门、出口设在北门。去公园的步行段到南门。北门到餐厅缺一段交通，提示「补一段路线」，可以先跳过。
- 同行者在 Overview 选「甲组一日游」或「乙组一日游」。两条路线指向同一条晚餐。拖动、改名或改期一次，列表、地图和已建 Day 页一起更新。
- 到场后从晚餐卡片直接打卡，选照片和餐厅纪念章。回到 Overview 看「我的足迹」。之后改计划，打卡的时间和地点快照保持不变。

## 2. 对照当前实现

以下路径用 [P](../src/tools/buckyos-agent/aiws-packages/team-trip/) 表示模板包，[A](../src/frame/aiworkspace/) 表示 AIWS，[D](../src/frame/desktop/src/app/aiworkspace/) 表示 Desktop 工作区，[T](../src/frame/desktop/tests/aiworkspace/) 表示端到端测试。

| 入口 | 0.1.12 已有 | 本轮缺口 |
| --- | --- | --- |
| [P/make.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) | `plan` 有相对日期、时段、时间、时长、地点、起终点及交通字段。已有 `stop` 表单和按天、餐饮、需预订三种展示 | 只有 `todos` 声明了树。Plan 的 `order` 是数字，表单未列出起终点、时长和完整参与范围 |
| [P/src/overview.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/src/overview.ts)、[bar.js](../src/tools/buckyos-agent/aiws-packages/team-trip/src/bar.js)、[pages.js](../src/tools/buckyos-agent/aiws-packages/team-trip/src/pages.js) | `places-map` 经 `table_view` 绑定 `overview-table`。已有个人参数、手机地图与列表切换、固定日期的 Day 页 | 分组依赖文本和「共同」，路线取自 `plan.route` 去重，标签查的是地点。当前行程由时间推算 |
| [A/controls/stops.ts](../src/frame/aiworkspace/controls/stops.ts)、[map.ts](../src/frame/aiworkspace/controls/map.ts)、[MapBody.tsx](../src/frame/desktop/src/app/aiworkspace/ui/controls/map/MapBody.tsx) | 支持按行程展示到访、候选选择、导航、步行路径和估算 | `stopOrder` 按日、时间或时段、数字顺序排序。`projectStops` 再排一次，只取单个地点。有 `stops` 投影时跳过 `config.routes` |
| [A/controls/tabledefs.ts](../src/frame/aiworkspace/controls/tabledefs.ts)、[标准表](../src/frame/aiworkspace/schemas/standard-tables.md) | 地点表单已有 `map-point`。`payload.view.columns` 从地点和 `place_media` 取地址、封面。已有足迹表、章库、相册、护照和时间线 | 还需地点出入口、地点样式和默认章、Plan 行打卡与个人足迹入口 |

沿用[模板分层](aiws-team-trip-layering-todo.md)。旅行规则、流程、示例提示词和文案放在 P 的生成器与 `src/`。公共控件只按显式配置处理通用的树序、地图、身份和记录操作，未配置时保持原行为。新增能力先用普通活动表验证，再用真实包验收。

## 3. 第一批 · 让 Plan、路线和地图共享顺序

先完成 P1–P3 的数据和编辑，再用 P4 的同一查询结果并行做 P5 分析和 P6 地图。P7–P9 可在相关字段确定后并行。旧实例样本在改模板前留存，见 P10。

### P1　把 Plan 变成可编排的 PlanItem 树

- [ ] 在 `P/make.ts` 的 `PLAN` 增加 `parent`（本表 `object_ref`，`ref_purpose: "record"`）和 `sort_key`（text），声明 `payload.tree = { parent_field: "parent", order_field: "sort_key" }`。复用 [树表约束](../src/frame/aiworkspace/core/src/tree.rs) 和 WebSDK 的 `aiws_tree.ts`。保留旧数字 `order` 供转换，新增、插入和拖动都写同一套顺序键。
- [ ] 沿用 `trip/summary.start_date` 和 D0、D1 等相对日期。建议在分页前按 `date` 排根节点，「未安排」置后。子活动随父项日期，同日按树序先父后子、同级手排。视图生成日期标题，跨页接续同一天。缩进、提升、拖动子树、移到另一天均保留原 `record_id`。跨日移动一次提交父引用、位置和子树日期，删除父项时可选择提升子项或删除子树。
- [ ] 筹备页 `plan-1` 用树形编辑。同步调整 `by-day`、`overview-table`、`trip-day-*-plan` 和地图，移除会覆盖手工顺序的 `stop_order`、旧排序与按组重排。日内不以 `time`、`period` 决定位置。日历仍按真实时刻展示，定位回原活动。
- [ ] 树查询不设置会摊平树的 `group`。列表按树序读取后分日呈现，折叠仅影响本人。筛选补入的 `tree.context` 祖先只用于看层级，不参与路线、计时或打卡。[TableCards](../src/frame/desktop/src/app/aiworkspace/ui/table/TableCards.tsx) 当前树模式跳过自定义卡片，需让按树序读出的活动仍能在 Overview 用小图、Day 用封面。验证跨分页和离线重开后顺序不变。

### P2　把「谁、在哪里、做什么、多久」放进活动表单

| 录入项 | 建议沿用或新增的字段 | 交互与含义 |
| --- | --- | --- |
| 活动名 | `title` | 选地点时给空标题预填地名。允许写「北门集合」等自定义标题。重名、改名和多次到访用 ID 区分 |
| 谁 | `audience`、`group_ids`、`members` | 默认全员，优先选工作区组，可补个人。详见 P3 |
| 在哪里 | `place`、`origin`、`destination` → `places` | 普通活动只选一个地点即可，起点取 `origin` 或 `place`，终点取 `destination` 或该起点。路线活动单独填起终点，缺一端就标「待补」，允许保存，不推断为原地往返。地点未核实时保留 `location_text` |
| 做什么 | `kind`、新增 `activity_tags`（多选） | 保留用餐、游览等类型，补起床、睡觉。建议沿用 `transport` 显示为「路线」，用 `method` 表示步行、驾车等。活动标签和地点标签分开筛选 |
| 多久、时间要求 | `duration_min`、`period`、`time`、`start_tz`、`end_tz` | 默认填预计时长，可留空。时段可选。只有预约、班次等有硬约束的活动才填准确时刻。算路耗时和推算时刻单独展示 |

- [ ] 扩展 `CONFIGS.plan.forms`，给「活动」和「路线」合适的字段分组及默认值。插入路线时预填前一项的结束地点、后一项的开始地点、日期和当前分支的参与范围，允许修改后确认。同步卡片、详情、日历、照片的字段映射和筹备页 Agent 提示词。
- [ ] 复用 `buckyos.place@1` 的 `category` 作为主类型，含驻地 `lodging`。为选项配置颜色，地点表、地点卡和图钉使用同一类型色。`tags` 支持多个标签，新增 `candidate` 布尔字段独立标记候选。沿用 `choices.selected` 处理互斥活动，候选地点可被多条计划引用。
- [ ] `place-edit` 复用两组 [map-point](../src/frame/desktop/src/app/aiworkspace/ui/table/PointField.tsx)，`lat/lon` 作为地点标注及入口，`end_lat/end_lon` 可指定出口，空时实时取入口。坐标成对保存或清除，零值有效。普通活动从起点入口到终点出口，路线活动从起点出口到终点入口。图钉位置、到达位置和离开位置分别验证。
- [ ] 沿用 `plan` 的可写本体和只读派生列。地址、封面、类型等按有效地点引用取值，直接读 `places`、`place_media` 的本体列。遵守 [view 的单层限制](../src/frame/aiworkspace/core/src/tableview.rs)，缺图、缺坐标或无权读依赖表时仍能编辑原行。

### P3　团队来自 Workspace 的 group

- [ ] 保留向导将成员绑定到 `companions` 的流程。筹备页「团队」展示可见的工作区组并链接到组设置，沿用 [acl.groups、acl.set_group、acl.members](../src/frame/aiworkspace/store/src/acl.rs) 的权限。保留 `roster` 供无账号同行者和预订核对使用，组成员关系只由工作区维护。
- [ ] `audience=all` 表示全团，作为默认选项。`all` 是保留名，避免创建同名组或改动 `@all` 授权。指定参与者时用 `audience=members`，取 `group_ids` 与 `members` 中个人 DID 的并集并去重。区分旧 principal、DID 与显示名，无法解析时保留待确认状态，不能扩大成全团。
- [ ] 建议 `group_ids` 用 `multi_select`，以 `group_id` 为选项 ID，复用 [has_any](../src/frame/aiworkspace/core/src/filter.rs) 筛选。由有权限者维护参与行程的组选项，不复制成员名单。组被删除时保留失效标记供核对，组标题只在可见范围内展示。
- [ ] 选择某组时带上全团活动，选择某人时带上全团、本人及可判定所属组。组改名不影响引用。成员变化后刷新路线、当前活动及 [预订覆盖](../src/tools/buckyos-agent/aiws-packages/team-trip/src/bookings.js)。无权展开名单时显示「待核对」。更新确认版本的比较项，起终点或参与范围变化触发复核。
- [ ] 核对 [HTML 扩展桥](../src/frame/desktop/src/app/aiworkspace/ui/extensions/bridge.ts) 的身份边界。当前扩展只能从 `context.principal` 直接取得登录主体，不能假设该值就是 DID。需要时由宿主按调用人权限提供本人 DID、可见组和选择器。筛选不改变身份、访问权限或组成员。

### P4　旅游路线列表保存查询

| 名称 | 筛选条件示例 | 颜色 | 描述 |
| --- | --- | --- | --- |
| 全部行程 | 无附加条件 | 深蓝 | 按天查看所有安排 |
| 甲组一日游 | D1 且（全团或含甲组） | 青绿 | 经公园到餐厅 |
| 乙组一日游 | D1 且（全团或含乙组） | 橙色 | 参观博物馆后会合 |

- [ ] 在筹备画布增加路线列表，建议用 `trip_routes` 表，每行用稳定 ID 存 `title / filter / color / description`。支持从当前筛选另存、修改、预览和删除。每张 Plan 至少有一条「全部行程」，空表或删除最后一条自定义路线后仍可选。删除路线保留所有活动。
- [ ] 区分「路线活动」与「旅游路线」。前者是有起终点、移动方式和预计时长的 PlanItem。后者只保存结构化条件，允许同一活动命中多条路线。条件支持日期、组或成员、活动类型、活动标签和地点标签。沿用地点标签的 `lookup_tokens`，按完整标签匹配。
- [ ] `P/src/bar.js` 通过 `aiws.params` 传路线 ID 和个人筛选值，`P/src/overview.ts` 将已保存条件与临时条件取交集。每张画布最多 8 个标量参数，`$param` 不接收整份查询。按允许的字段和操作符把条件转成过滤表达式，复用 [table_view 的附加 filter](../src/frame/aiworkspace/core/src/params.rs) 和 [intersectFilters](../src/frame/desktop/src/app/aiworkspace/api/tableQuery.ts)。补齐表与地图共用这份临时条件的传递和刷新逻辑。
- [ ] 继续让地图跟随 `overview-table`。命名展示用于定义布局和表单，应用展示会复制 Block 配置，切换个人路线只更新个人选择。两名同行者独立切换，`head_seq` 不变。路线条件引用失效时给出修复或重选入口，不能静默放宽为全程。
- [ ] 按天取得完整树序，过滤上下文祖先和未选中的互斥活动，按 `record_id` 去重。保留同一地点的多次到访。筹备页能查看所有备选。共同活动在每条命中路线各出现一次，查看全部时也只列一行。快速切换、翻页或撤权后丢弃旧查询结果。

### P5　只提示问题，修正由人决定

- [ ] 在筹备页提供「检查行程」，按天、按实际同行分支检查相邻项。全团活动并入每个分支。跳过其他组、未决备选和仅用于显示层级的父项。按餐饮或标签临时缩小列表时，回到该路线的完整当天序列判断衔接，避免把被隐藏的路段报成缺失。
- [ ] 行旁提示原因，可跳转到相关活动。查看分析不写数据，只有采纳建议才提交。插入前复核相邻 ID、版本及位置，避免两人同时补同一段。

| 情况 | 提示与可选操作 |
| --- | --- |
| 上一项结束位置与下一项开始位置不衔接 | 比较地点引用和实际出入口。建议在两项间插入「路线」，已有路线则核对其起终点。可忽略 |
| 当天第一项并非在驻地起床，或末项并非在驻地睡觉 | 分别建议补「起床」「睡觉」。允许换酒店、首末日赶路和夜间交通 |
| 预约时间倒序、重叠或中间预计时长超过可用时间 | 给出冲突项和差额，按日期及时区计算。缺少依据时提示信息不足，保留手排顺序和原时间 |
| 地点未定、引用失效、缺坐标或路径不可用 | 区分「待补地点」「待定位」「待算路」，给出编辑或重试入口。已知地点不同仍可建议补路线 |

### P6　地图按活动画方向，步行段准备真实路径

- [ ] 在 `A/controls/stops.ts`、`A/controls/map.ts` 和 `D/ui/controls/map/MapBody.tsx` 增加可选映射，接收视图顺序、起终点、出入口、逐段移动方式、路线色和路径数据。让 `projectStops` 在此模式保留查询顺序，显式路线活动生成一段，不再重复连接其两端。全局 `travel_mode=walking` 会把相邻站都当步行，不能用于混合交通。
- [ ] 在 [RouteLines](../src/frame/desktop/src/app/aiworkspace/ui/controls/map/RouteLines.tsx) 沿线画方向箭头。箭头用旅游路线色，图钉用地点主类型色。点箭头可回到路线活动，点同一图钉可选不同到访。无路线活动时用明确标注的顺序指示，缺位置、跨天或分组并行时不跨段连线。
- [ ] 筹备页增加「准备步行路径」。按路线活动的起点出口、可选途经点和终点入口，复用 [useWalkingRoutes](../src/frame/desktop/src/app/aiworkspace/ui/controls/map/useWalkingRoutes.ts) 和 `walkingResponse / matchesStops`。保留现有在线服务提示、限流和停用设置。区分途经点 `path` 与真实路网结果 `walk = { points: [{lat, lon}, …], metres, seconds }`。
- [ ] 当前在线结果只缓存在内存。显式准备时按活动 ID 保存可复用结果和输入摘要，长路径超过 [JSON 单格 16 KiB](../src/frame/aiworkspace/core/src/value.rs) 时用工作区资源引用。端点、坐标、途经点或方式改变后旧结果失效，迟到响应不得覆盖新段。纯浏览不写共享数据。
- [ ] 地图、路线卡和每日汇总共用同一份距离与时间估算。优先读有效的已备路径，断网能显示本地已有数据。缺坐标、未算出或失败的步行段标注状态，支持重试，不用直线代替真实路径，不计入已知里程，不覆盖用户填写的 `duration_min`。

## 4. 第二批 · 地点、足迹和在途协作

### P7　地点有专用 Notes 和 AIGC 足迹章

- [ ] 从地点表、地图地点详情打开同一组便签，`buckyos.annotation` 的目标为 `places` 的 `table_record`。区分「这个地方的攻略」和「这一次活动的讨论」。同地二访共用攻略，活动讨论各自保留。
- [ ] 在模板主题 `theme.styles` 定义地点专用的底纹和边框，为地点关联的便签预选 `style.look`，允许手动换样式。[Looks.tsx](../src/frame/desktop/src/app/aiworkspace/ui/notes/Looks.tsx) 当前仅自由布局绘制背景图和切片边框，需补齐 Notes、Day 流式布局和记录详情的底纹、边框显示，长文本和无图时仍可读。
- [ ] 在地点详情提供「生成纪念章」。用地点名、类型和用户选定的特征生成可编辑提示词，接入已有 [Agent 生图工具](../src/tools/buckyos-agent/commands/gen_image.ts) 产出候选图。预览、重试、选定后由工作区 owner 放入 `stamps-d`，用地点记录 ID 关联默认章。生成不可用时可手选已有章、上传或跳过。
- [ ] 沿用[章库授权](../src/frame/aiworkspace/store/src/footprint.rs)和 `meta.footprint_stamps`。打卡预选该地点可用的章，可替换或取消。足迹存当时所用的图片对象 ID，更换地点默认章不修改旧足迹。

### P8　从 Plan 直接打卡，在 Overview 看「我的足迹」

- [ ] 在筹备 Plan 行、Overview 卡片和 Day 活动详情提供「打卡」，保留画布原有的「+」。复用 [QuickActions](../src/frame/desktop/src/app/aiworkspace/ui/canvas/QuickActions.tsx) 与 [FootprintPanel](../src/frame/desktop/src/app/aiworkspace/ui/table/FootprintPanel.tsx)，带入 `itemId / placeId / place` 并补默认章。路线活动允许选择起点或终点。预填实际当前时间，提交前可调整。恢复旧草稿时避免串到另一个活动。
- [ ] 先用 AIWS 公共面板，模板可定制入口、预填和表单呈现。两种界面都由本人确认，沿用 `ndn.buildFootprint → addFootprint → table.put_footprint`、`expect`、幂等键与草稿重试。保留 `item → plan`、`place → places` 的本地引用。没有 DID 或追加权限时说明原因。
- [ ] 支持随手拍、选本地照片或复用本人已上传的照片。新照片通过 `uploadAsset` 上传，成功后将对象 ID 放入 `attachments`。上传失败保留草稿，重试复用成功项，防止重复打卡。上传附件和共享到 `photos-d` 是两个动作，若选择加入相册，再复用同一原件并关联活动与地点。
- [ ] 在 Overview 增加「我的足迹」，复用 `footprints` 的时间线或护照展示。按 `actor = session.info().did` 取本人记录，默认仅计 `self / signed`，可点回活动、地点和照片。无 DID、空记录、撤权分别处理。照片的 `added_by` 表示提交者，现有 `$viewer` 返回 principal 且只支持 person 字段，两者都不能代替足迹作者 DID。

### P9　分开维护旅行状态、当前活动和通知

| 共享信息 | 建议位置 | 谁能做什么 |
| --- | --- | --- |
| 旅行状态 | `trip/summary.status` | 有编辑权限者在筹备画布切换「筹备中 / 筹备完成 / 在路上 / 结束」，默认筹备中。Overview 同步显示。日期变化、打卡、发布回忆页均不自动切换 |
| 当前活动 | `current_activities`，每个范围一条 `scope_type + scope_id → item`，`item` 引用 Plan | 默认不设置。设置时优先提供「全团 all」，可按 group ID 或 DID 设置、切换和清除。当前浏览或选中某行只影响本人 |
| 重要通知 | `notices`，保存短标题、目标便签引用、启用状态与顺序 | 有权者在筹备页选已有 Notes 发布、排序和撤下。Overview 只轮播已启用且本人可读的通知 |

- [ ] 在 [P/src/panel.js](../src/tools/buckyos-agent/aiws-packages/team-trip/src/panel.js) 接入旅行状态切换。在 Plan 行菜单加「设为当前活动」，选择范围后保存。清除只影响该范围。
- [ ] 在 `bar.js` 读取当前活动，点击定位到原行或地图。建议按「本人 DID → 所属组 → all」查找，多个组指向不同活动时并列显示组名供选择。按记录版本处理并发，引用失效提示重新设置。无显式设置时，现有 `status()` 仅显示「按计划推测」和下一项。
- [ ] 通知复用 `journey` 和 `placement.viewport` 浮层。单条常显、多条滚动，可暂停或切换，无通知时收起。点击打开对应的原始 Notes 讨论，复用 [记录讨论入口](../src/frame/desktop/src/app/aiworkspace/ui/notes/Targets.tsx)，补齐扩展事件到具体便签的定位。撤权、删除后移除旧摘要。手机上避开地图按钮、左下角筛选条和快捷加号。

## 5. 升级、回归和交付

### P10　旧实例转换与新建分开验证

- [ ] 先保存一份 0.1.12 包和有真实引用关系的工作区副本。[现有迁移逻辑](../src/frame/aiworkspace/store/src/template/migration.rs) 处理控件、画布和配置。安装新包、`ext.upgrade` 更新控件定义、给旧表增列和回填数据分开执行。补可预览、可重试的转换步骤，安装和预览不改已有工作区。
- [ ] 预览旧数据的映射。按旧版实际可见的日内次序一次性生成文本顺序键，保留已有记录 ID。把旧 `route` 文本转成可编辑查询，核对共同项。旧 `group`、本地账号和 DID 只在对应关系明确时转换，无法确认的列出原值供处理。保留自定义筛选、布局、ACL、讨论、订单、照片、足迹和已建 Day 页。
- [ ] 在副本演练取消、确认、并发冲突、中断重试和回退。重复执行不增加活动或路线。升级后再克隆、导出导入，所有引用指向各自工作区。仅模板内容变化按包版本交付。若涉及已发布落盘格式，按仓库规则一并处理版本、Node Updater reader 和转换测试。

### 验收用例

下表列出要补的用例，`.spec.ts` 均位于 T。

| 用例 | 操作与通过条件 | 回归入口 |
| --- | --- | --- |
| A1　树序 | 把 15:00 的活动排在 09:00 前，另加一条仅有时长的子活动。保存、刷新、离线重开，列表和地图仍按手排顺序。父项被筛掉时只在树中补上下文，地图不多一站 | `table-tree.spec.ts`、`table-defs.spec.ts`、`table-view-part.spec.ts` |
| A2　分组 | 用 §1 的 7 条活动，甲路线 6 条，乙路线 5 条，共同晚餐同一个 ID。只给甲组补公园到餐厅的步行段，全表 8 条，甲 7 条，乙仍 5 条。两人独立切换地图和列表不改共享版本。复测墨西哥 D5 分组晚餐和 D7 空态 | `team-trip.spec.ts`、`trip-bar.spec.ts` |
| A3　步行 | 去公园到南门，离开从北门出发。箭头方向、距离、估时与路网结果一致。改出口只使受影响的路段失效。模拟超时和迟到回包，不再显示过期路径，缺段不计入汇总 | `A/controls/map_test.ts`、`A/controls/stops_test.ts`、`map.spec.ts` |
| A4　打卡 | 同一地点到访两次，从第二次活动打卡，附两张照片并中断重试。最终一条足迹、两个可读附件，关联第二次活动。另一人的「我的足迹」不混入。换章、改 D0 后旧足迹不变 | `footprint.spec.ts`、`team-trip.spec.ts` |
| A5　在途 | 筹备手动切换四态。全团、分组、本人逐层设置再清除当前活动，含多组冲突和全部未设置。通知可打开原便签，撤权后摘要消失。桌面、320 像素窄屏和横屏均可操作 | `trip-bar.spec.ts`、`sticky-note.spec.ts`、`floating-block.spec.ts`、`permissions.spec.ts` |
| A6　地点 | 同名地点用不同记录，改主类型只改对应地点的颜色。切换候选不改变互斥活动的选择。两次到访共用一份带底纹和边框的攻略。生图失败可不盖章打卡，生成成功后本地点能预选专用章 | `team-trip.spec.ts`、`table-defs.spec.ts`、`sticky-note.spec.ts` |
| A7　分析 | 忽略缺段、缺少驻地和预约冲突的提示仍可保存。临时只看餐饮不产生虚假断点。两人同时采纳同一补段建议，只生成一条路线活动 | `team-trip.spec.ts`、`trip-bar.spec.ts` |

### 实现后的交付检查

- [ ] 通用能力有改动时核对控件契约、SDK、服务端与离线副本，并更新受影响的扩展手册。仓库根运行 `uv run --no-project python .github/scripts/check-aiws-layering.py`。从 `src/` 运行 `deno test frame/aiworkspace/controls/stops_test.ts frame/aiworkspace/controls/map_test.ts` 和 `cargo test -p aiworkspace-store --test read_tree --test read_params --test tableview --test footprint`。
- [ ] 在 P 运行 `deno run -A make.ts`，核对 `app.json` 补丁版本递增、清单及生成的 `controls/`、`templates/`。在 `src/` 运行 `uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'`，在同一目录运行 `uv run python frame/desktop/tests/aiworkspace/pack-trip.py <输出目录> --version <包版本>`，用 `buckyos pikg info <包路径>` 核对 [打包结果](../src/frame/desktop/tests/aiworkspace/pack-trip.py)。
- [ ] 在 `src/frame/desktop/` 将 `AIWS_E2E_PIKG` 和 `AIWS_E2E_PACKAGE_VERSION` 设为该包绝对路径与版本，执行 `pnpm exec playwright test -c playwright.aiworkspace.config.ts team-trip.spec.ts trip-bar.spec.ts`。另在无旅行包环境跑通用控件回归。分别记录真机、真实步行服务和 AIGC 的实测结果，模拟响应单列。
