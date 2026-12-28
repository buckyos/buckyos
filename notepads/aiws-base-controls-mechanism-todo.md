# AIWS 基础控件与机制改进 · 主 TODO

2026-12-12 立项，2026-12-13 按实现回查。核对基线为 buckyos `b49f56b93`、buckyos-websdk `4726a28`，Team Trip 实施提交为 `15b9fa3ea`。

**这份主 TODO 统筹从团队旅游设计拆出的基础控件工作。** B1–B24 保留原编号，按 §2 找专项，按 §3 看实际能力和缺口，按 §6 复查交付。专项维护实现细节和用例，模板的业务流程见[团队旅游模板 TODO](aiws-team-trip-template-todo.md)，已跑过的流程见[0.1.8 验收记录](aiws-team-trip-acceptance.md)。

**立项时的阅读体验。** 查看条、地图、日页、便签、照片、足迹已经能围绕同一份行程协作。当前 DV 的主要问题是桌面总览裁掉行程表，手机卡片重复日期和空字段，两家人的安排和会合点难找。这次按[基础控件视觉专项](aiws-base-controls-visual-todo.md) V01–V04 先解决无图时的阅读，再接主题和素材。

**本轮实现。** 阅读排版、分组卡片、通用参数、共享主题、快捷表单和 Team Trip 0.1.9 已接入代码。下文勾选表示对应机制已实现。现场和兼容性验收另见[本轮记录](aiws-base-controls-acceptance.md)，不据此推断现有 DV 已应用新版。

**第 9 章已无待答问题。** Q1–Q9、Q11 已有专项决定或运行中的做法。Q10、Q12 已确认，允许模板作者通过 URL 导入字体以控制包体积，署名先做到 Block 和便签级。对应的开发与验收见 B21、B11。

## 1. 分工和判断依据

- 需求来自[原始设计详录与开发实施指南](AI_Workspace_团队旅游模板_原始设计详录与开发实施指南.md)和[优化设计](AI_Workspace_团队旅游模板优化设计.md)。通用控件通过字段、绑定、视图和个人状态复用。Day、同行组、订单和回忆页等业务含义由模板给出。
- 同一条数据可以出现在多个 Block。临时查看不写共享事实，选中某位成员不改变访问权限。手机阅读、电脑批量编辑和 Agent 读写要能回到同一条源记录。
- 专项开头的立项状态和旧复选框可能早于实现。下文“已落地”指列明的范围已有实现，“部分落地”列出还差什么，“已撤下”表示原方案已有明确替代。测试文件是复查入口，实际跑过的范围单列在 §7。
- 后续完成专项时，在这里更新对应 B 项、受影响的 Q 项和验收链接。保留原编号，避免同一件事在两份清单里分别排期。

路径缩写沿用 `A/`（`src/frame/aiworkspace/`）、`D/`（`src/frame/desktop/src/app/aiworkspace/`）、`P/`（`src/tools/buckyos-agent/aiws-packages/team-trip/`）。Desktop 用例位于 `src/frame/desktop/tests/aiworkspace/`。

## 2. 专项索引

| 入口 | 承接的工作 | 主 TODO 继续跟进 |
| --- | --- | --- |
| [Team Trip 分层修正](aiws-team-trip-layering-todo.md) | 业务控件回到模板包，验证无包运行、独立安装和旧实例转换 | B1–B4、B19、B23–B24 的通用接口及非旅行模板回归 |
| [Table 扩展机制](aiws-table-extension-todo.md) | 可复用的字段编辑器、记录表单、卡片和命名视图，地点输入与 Map 双向选点 | B1–B5、B14、B19 的查询一致性、草稿提交与跨模板复用 |
| [悬浮 Block](aiws-floating-block-todo.md)、[团队旅游 TR03–TR06](aiws-team-trip-template-todo.md) | B1–B4、B14–B15 的查看条、个人切换、地图和手机主体 | 通用参数、视图复用、分组和卡片 |
| [表格交互](aiws-table-grid-interaction-todo.md)、[树形表格](aiws-tree-table-todo.md) | B4–B5、B13 的编辑、引用和父子结构 | 引用反查、人员字段和个人视图 |
| [待办与日历](aiws-todo-calendar-todo.md) | B6、B8、B13、B22 的负责人、相对时间、子任务和状态外观 | Plan 投影由 TR07 接续，其他控件复用人员和选项外观 |
| [便签](aiws-sticky-note-todo.md) | B9–B12、B19–B20、B24 中的讨论、快捷发帖、命名样式和导航 | 普通 Block 作者、地点标签 |
| [地图 T18–T20](site-group-trip-story-todo.md)、[团队旅游 TR04](aiws-team-trip-template-todo.md) | B12、B14–B15 的图钉、路线、到访和贴纸 | 普通地图兼容、分类和图文布局 |
| [目录控件](aiws-directory-control-todo.md)、[目录照片与精选墙](aiws-directory-photos-todo.md) | B16–B18、Q8、原验收第 6 组，含旧精选墙交互稿 | 在表格、地图、回忆页复用有权读取的图片 |
| [足迹](aiws-footprint-todo.md) | B4、B7、B17、B19、B22 中的提交者、照片关联、盖章与护照 | 通用表单入口和素材引用 |
| [场景模板](aiws-scene-template-schema-todo.md)、[工作区克隆](aiws-workspace-clone-todo.md)、[团队旅游 TR02、TR08–TR12](aiws-team-trip-template-todo.md) | B19、B23–B24 的模板配置、首页、日页和重用 | 新增配置和素材随包、克隆、导入后仍可用 |
| [基础控件视觉专项](aiws-base-controls-visual-todo.md)、[打印与 PDF](aiws-print-pdf-export-todo.md) | V01–V09 接续 B1–B4、B11–B12、B14–B15、B20–B22，T00–T02 管模板素材 | 阅读排版、主题、无图回退、打印一致性 |

## 3. B1–B24 实施状态和剩余工作

### 3.1 视图与参数

**B1 画布参数 · 已落地。** `config.params.definitions` 逐项声明 `expose:true` 向本页扩展开放，`embedded:true` 可隐藏默认参数条。HTML 宿主接口 8 的 `aiws.params.get/watch/set/reset` 复用声明校验和个人 `surface:<id>/params`。焦点和链接覆盖只留在窗口。查看条的业务条件由 `P/src/overview.ts` 声明，通用入口见 `D/ui/controls/schedule/params.ts`。

- [x] V03 日期、同行组和紧凑筛选已接入。通用参数支持数字、文本、日期、选项、记录及人员，可声明静态选项或取字段值。链接 `p.<id>` 只覆盖当前窗口，CLI 的 `read` 和 `sql` 支持 `--view`、`--param`。

**B2 条件里的参数与查看者 · 已落地。** `A/core/src/params.rs` 在分页前对表格、读视图与许愿格输入求值。交互选择来自本人，后台运行使用默认或显式值，实际输入随运行记录保存。失效声明、错类型、无效选项与主动选择全部分开处理。`all_value` 与 `empty_value` 分别表达跳过条件和等值查询空字段。`and/or` 可用 `when` 整组启停。记录引用的 `in` 条件用 `lookup_tokens` 在可读目标表精确匹配。

- [x] 给表格条件、`doc.read` 的 `table_view` 和许愿格输入约定同一套类型检查、缺参诊断和求值规则。交互读取用本人选择，后台运行用共享默认或显式输入并记录取值。`$viewer` 取实际查看者，不能用筛选框选中的成员代替。区分“全部”和错误参数，不能因参数失效意外放宽筛选。

**B3 数据控件跟随视图 · 已落地。** 表格合并共享视图、画布参数和个人筛选。地图和 HTML 控件可用 `bindings` 的 `table_view` 选择器读取同一筛选结果。目录 `fixed_day` 支持固定值或参数引用。通用参数条可浮动，`table_view` 和 `table_query` 已接入内置数据控件、组合控件及 HTML 桥。见 `D/api/tableQuery.ts`、`D/ui/controls/data/records.ts`。

- [x] 待办、日历、HTML 控件和组合投影消费 `table_view` 或 `table_query`。普通议程复测确认切换和清除参数时都能刷新，故意延迟的旧响应不会覆盖当前选择。

**B4 分组、卡片与个人临时筛选 · 已落地。** 表格布局依次取个人设备选择、Cell 默认、手机卡片或电脑网格。可另设 `config.card`，支持时间线、分组和摘要。未配置或标题失效时沿用普通卡片。树形层次、组折叠、个人布局和个人筛选分别保存。实例 `on` 的 `open` 用 `surface` 和 `destination` 限定目标，用 `binding` 和 `record` 校验记录来源，`reveal` 可切换手机主体。

- [x] V04 做字段角色、组标题与计数、个人折叠、长文字和空值布局。分清树的父子关系与按字段分组。分组先用已有字段，再补记录引用和人员。
- [x] 让 Block 的个人筛选和排序可重开、可清除，清除后回到共享视图。与已有布局偏好、树折叠状态分别核对。

### 3.2 关联与人

**B5 记录引用 · 已落地。** `object_ref` 配 `ref_purpose: "record"`、`ref_table` 和 `table_record` 选择器。支持标题、搜索、等值、集合和空值条件，SQL 可按目标记录 ID 联表。目标已删或不可读时统一显示不可用。树形父字段和 Plan 地点已在使用。见 `A/core/src/tree.rs`、`A/core/src/sqlview.rs`、`D/ui/table/recordRefs.tsx`。

- [x] 选择时可就地新建，记录详情按权限列出反向引用，卡片可按引用字段分组。

**B6 人员字段与创建者 · 已落地。** `person` 支持单人和 `multiple`，保存主体 ID。SQL 的 `_created_by`、`_created_at` 取插入提交的归属和接受时间。导入与克隆以新工作区的插入为准。没有创建证据时，本人条件不能退化为全部。

- [x] 统一表格、待办、便签的姓名与头像回退，补人员分组。创建者和创建时间供 SQL 查询及本人筛选的工作与 B2 一起做，区分创建者、负责人和参与人。

**B7 提交者一人多条 · 已落地。** 每表至多一个文本提交者字段，只能在空表设置或清除，由服务端填入。默认每人限一次，`once: false` 允许多条。只有追加权的人只能改删自己提交的记录。足迹使用该规则，便签另走批注权限。见 `A/core/src/plan_table.rs`。

- [x] 在 `D/ui/FieldManager.tsx` 补提交者声明和次数设置，覆盖已有数据、只追加成员及无权改结构的情况。

### 3.3 时间

**B8 相对日程、基准日和投影 · 已落地。** 表的 `base_date` 可直接给日期，也可引用当前工作区的格子或配置属性。日期写 `D1`、`D-3`，时刻可写 `D0T09:15`。基准日未知或不可读时保留相对值，标签支持 `relative_day`。见 `A/core/src/reldate.rs` 和 `D/ui/blocks/labelBlock.tsx`。

Team Trip 用普通 `plan` 表的 `date / period / time`，基准引用 `trip` 表 `summary` 行的 `start_date`。日历通过 `plans` 和 `plan_fields` 投影。只有时段时保留时段名，不编造钟点。未排日期和等待基准日的条目分别处理。改 D0 不复制事件，也不平移订单原服务日、足迹或照片。当前日历里的 Plan 禁止拖动，编辑回源表。原稿的拖动写回仅在需要日历直接改计划时再评估。见 `D/ui/controls/calendar/model.ts` 的 `projectPlans`。

### 3.4 讨论与协作

**B9 讨论与结论 · 已落地，按便签专项替代原方案。** 共用 `buckyos.annotation` 的 note，可贴在 Block 或记录上，支持回复、投票、参与者和带引用的结论。作者或有相应更新权的人可以改结论。同一条便签在多处显示。确认候选是单独操作，写结论不会替换行程。见 `D/ui/notes/Discussion.tsx`、`D/ui/notes/Card.tsx`。

**B10 富文本内嵌讨论卡 · 已撤下。** [便签专项](aiws-sticky-note-todo.md) Q7 明确便签放在富文本外。日页用独立 Cell 引用原便签。保留已有 `object_embed`，撤下插入讨论的斜杠菜单及其验收要求。

**B11 作者信息 · 已按 Q12 落地。** 普通流式 Block 开启 `theme.creators` 时显示 `created_by`。便签和回复分别显示作者。普通文本不逐段署名。

- [x] 按 Q12 在普通流式 Block 上提供可选的创建者提示，缺头像时显示姓名或首字。与 V08 一起检查多人编辑同一 Block 后仍标为“创建者”，便签和回复各自显示作者。段落级署名留到后续。

**B12 地点按钮 · 已落地。** `A/controls/navigation.ts` 已提供共用导航，地图、查看条和便签结论已接入。

- [x] 在普通表格、记录详情和 label 复用地点标签与导航，传递可用的出行方式。分别检查只有文字、坐标齐全和目标不可读三种情况。

### 3.5 待办

**B13 负责人、子任务、不适用 · 已按专项落地。** `buckyos.todo@1` 用 `assignee` 和同表引用 `parent`，兼容旧 `ext.assignee`。父子任务独立完成，看板上子任务有各自的卡片。结束状态为 `done` 和 `skipped`，表里声明了后者才可选“不适用”。状态外观和“只看我的”已有实现。见[待办与日历](aiws-todo-calendar-todo.md)和[树形表格](aiws-tree-table-todo.md)。

原稿的 `closed_options` 不再排期。按负责人分组、人员头像复用归 B4、B6。“只看我的”是控件筛选，不能据此推断普通表已支持 `$viewer`。

### 3.6 地图

**B14 地点、到访和候选 · 已落地。** `A/controls/map.ts`、`A/controls/stops.ts` 支持多张 `places`、可选的单张 `stops` 和 `choices`。自定义来源用 `stop_fields` 显式映射，`period_hours` 指定时段排序。当前位置和下一项策略由业务包提供。同一地点按表和记录去重，图钉详情保留多次到访。未选中的备选项不连入路线，只有文字的地点不造坐标。未绑 `stops` 的普通地图仍按地点表显示。

- [x] 普通地图 `config.day` 接受正整数、日期和 `none`，行程投影单独保留 D0。旧地图继续可读。
- [x] 分类可多选，颜色和图形配合文字。显示未引用地点由 `show_unreferenced` 控制，与互斥候选分开。

**B15 图钉旁的便签和照片 · 已落地。** 地图内按投影位置显示地点批注摘要和至多两张照片，拖动握柄只更新个人 `block:<mapId>/stickers`，图钉离开视野时贴纸一起隐藏。见 `D/ui/controls/schedule/LinkedPhotos.tsx` 的 `MapStickers`。

- [x] 在 V06 验证缩放、拖动、重开和撤权。跨 Block 的 `placement.anchor`、边缘收纳和图片两点标定仍属备选，当前地图不依赖这些扩展。

### 3.7 素材

[目录照片与精选墙专项](aiws-directory-photos-todo.md)接管 B16–B18、评分决定和完整验收。以下只列其他控件可依赖的行为和限制。

**B16 元数据与评分 · 已落地。** `dir.list` 提供相机、拍摄当地时间与日期、时区推断标记和 `day` 等信息。评分返回 `mine / by / total / count / avg`，总分和平均分适用不同场景，见 Q8。入口为 `A/server/src/directory.rs`。

**B17 跨目录查询与关联 · 已落地。** `dir.query` 可查 1–100 个目录，跳过无权目录，支持过滤、排序、分组和 `top_per_group`。显式按组取前 N 时组内按对象 ID 去重。已有 `dir_query` 选择器。Team Trip 复用 `photos-d`。手工关联用 `dir.link`，保存在目录的 `links`。地点优先取显式关联，再查唯一匹配的足迹，无足迹线索时再用 GPS 和目录默认地点，多条足迹或多个 GPS 候选冲突时不猜。`dir.list` 和 `dir.query` 接受 `item_fields`、`place_fields`、`footprint_fields`。扩展用 `input(name).listing` 传绑定名。见 `A/server/src/photos.rs`。

**B18 上传、恢复与去重 · 已按专项落地。** 目录有拍照入口。队列按用户和工作区存入 IndexedDB，刷新后暂停，用户可重试。缓存失败会提示仅存内存。普通目录内同内容跨成员去重，沿用已有成员和关联。成功提示前回读成员、对象 ID、长度和原件前 64 KiB，小文件比对全文。见 `D/ui/directory/uploads.ts`、`D/api/session.ts`。挂载目录只在有内容标识且大小不超过 `CHUNK_DEFAULT_SIZE` 时尝试去重，不能承诺同等效果。

### 3.8 入口

**B19 快速添加 · 已支持声明式快捷入口。** 画布可覆盖工作区 `toolbar.zones.quick`。`form`、`upload`、`note` 和 `footprint` 按目标和权限显示。`selection` 声明关联来源、标题、筛选字段和参数名。`config.context_actions` 可将指定来源的记录、日历或讨论交给可信实例，控件从 `aiws.context.action` 读取上下文。见 `D/ui/canvas/QuickActions.tsx`、`D/ui/extensions/ContextAction.tsx`。

- [x] 通用 `form` 支持个人、时间和参数默认值、询问列、可选定位、拒绝后手选、附近地点排序及多文件上传后一次确认。已实现的串联限于上传接表单，未开放任意脚本或动作链。

### 3.9 外观

**B20 主题与命名样式 · 已落地。** `D/ui/canvas/theme.ts` 合并工作区和页面主题，按控件类型解析命名样式及实例覆盖。页面设置和阅读入口可预览、保存及恢复继承。便签保留原 `styles`。`reading.header` 支持可读字段和行数绑定，`nav`、区域与主题槽位由模板声明。管理员从模板库选择来源，预览后带模板摘要及主题版本确认。见 `D/ui/canvas/ReadingSurface.tsx` 和 `ReadingSettings.tsx`。

- [x] 按 V05 实现系统默认 → 工作区 → 画布 → 适用的命名样式 → 实例覆盖。支持预览、清除和继承。切换不改源数据，不影响 Desktop 外壳，无主题时保持现有外观。

**B21 字体 · 已按 Q10 落地。** `theme.fonts.heading/body` 通过 HTTPS URL 按需加载。打印只用本地可用字族及 `config.fonts` 后备映射，不访问外部字体地址。

- [x] 按 Q10、V05 允许模板作者通过 URL 导入字体，供标题或正文选用。选择 URL 时，模板只保存字体地址和字族等配置，按需加载，字体文件不打进模板包。未配置时沿用系统字体。
- [x] 对比添加 URL 前后的包内容，确认没有新增字体文件。导入和克隆后保留引用。分别验证正常加载、离线、地址失效和缺字时的屏幕显示与打印，字体不可用时回退到可用字族，正文仍可读。

**B22 装饰素材、选项颜色与图标 · 已落地。** `OptionDef` 已有 `color` 和 `icon`，待办状态和部分表单已使用。便签命名样式可引用图片资产，label 背景图仍只接收 HTTP(S) 地址。足迹章库、用户相册、模板装饰有不同用途。

- [x] 普通表格、地图和表单统一消费选项外观，除了颜色还要有文字或图形。按 V05、V06 和 T01–T02 增加可移植的标题图和装饰引用、权限检查及缺图回退。
- [x] T00–T01 已把 6 张源图转换成两套共 22 张独立 WebP。旧版 0.1.8 未包含这些图片。安装新包不会自动修改旧工作区。

### 3.10 工作区

**B23 标签与默认画布 · 已落地。** 根配置支持 `tags`、`default_surface` 和封面。首页用 `ws.list` 的标签筛选，进入工作区从 `ws.get_info.settings.default_surface` 取默认页。模板默认 Overview，回程后可确认把回忆页设为首页。入口顺序见 Q9。见 `A/store/src/service.rs`、`D/ui/shell/WorkspaceShell.tsx`。原稿的标签上限 16 和列表返回默认页未作为现行契约。根配置要求 `manage`，画布共享配置默认要求 `structure`，背景和纸张大小保留 `update`。Cell 与容器的 `def_ref`、`bindings`、`on` 变更也需 `structure`。

### 3.11 当日文档

**B24 当日文档 · 已按活视图落地。** 扩展通过 `aiws.openPage(seed)` 和 `aiws.page(spec)` 使用工作区里已有的定义和绑定创建流式页或自由页。页面、配对目录和块一起提交。并发冲突后核对类型、目录、种子和定义，匹配才复用，保留手工内容。会场页、日页和回忆页均可使用。见 `D/ui/extensions/pages.ts`、`P/src/pages.js`。

当日 Plan 卡片用 `fixed_day` 和 `date = D1` 等值条件读源表，旁边是建页时已有的便签引用、独立补充正文和当天相册。手机打开当天页可一次定位当前或下一项。条目跨日后视图随数据更新，独立放置的便签和人工段落不会自动搬家。`ext.add_from_template` 的普通加页操作从调用者的模板库读取。`aiws.page` 通过同一接口指定 `instance_id`、`parent_id:"surfaces"` 和 `page`，按实例绑定校验可读来源，复用引用重映射及 `id_seed` 去重。`id_seed` 与 `page.seed` 一致。成员无需另装模板，在线建页后可在本地重开。

## 4. 已有机制与边界

- **互斥候选**由 `root.config.record_selection` 声明，组记录的 `selected` 引用当前选择，内核校验组内关系和移出清理。结论、确认选择、外部订座分别处理。
- **足迹与印章**已有 `cyfoot` 对象、`buckyos.footprint@1` 标准表及独立 `stamps-d` 章库。模板装饰不能生成到访事实，也不能混进用户照片、评分或选片。
- **访问范围**沿用表、目录、对象权限和提交者规则。敏感原件放受限目录。个人筛选、隐藏字段和查看其他成员安排都不构成授权。
- **地图**沿用地理坐标、瓦片、路线与导航。插画只做示意，不能替换真实分段、距离、署名或导航目的地。无坐标保留文字。

## 5. 当前版本与兼容

| 层次 | 核对结果 | 依据 |
| --- | --- | --- |
| 内容格式 | 按能力支持 `1.3`，兼读 `1.0`、`1.1`、`1.2`。动态参数等新语义需要 1.3。内容根按用到的能力标最低格式。记录引用、人员、选项外观、树、相对日期和便签扩展已纳入 | `A/core/src/model.rs`、`A/core/src/materialize.rs`、`src/kernel/node_updater/readers.toml` |
| 提交协议 | `1.3`。与内容格式分别演进 | `A/core/src/model.rs` 的 `PROTOCOL_VERSION` |
| 内置控件 | params **1**、map **5**、calendar **4**、todo **2**，四份契约的 `manifest_version` 均为 4 | `A/aiws/contracts/{params,map,calendar,todo}.json` 中的 `version` |
| HTML 宿主接口 | 支持 2–8，8 增加隔离 iframe、个人参数、记录定位、上下文动作和按需建页 | `A/core/src/types.rs`、`D/ui/extensions/htmlRuntime.ts`、`activity-template.spec.ts` |
| Team Trip | manifest 7，业务 schema `team-trip/v0` 随包分发。安装、定义升级和旧实例首次转换独立。管理员预览 `meta.migration` 后带摘要和工作区版本确认 | `P/app.json`、`P/make.ts`、[分层修正](aiws-team-trip-layering-todo.md) |

后续按实际变更核对格式、reader、服务、控件契约、SDK、CLI、WASM、打印和手册。原稿预估的版本升级已被上表取代。普通工作区、旧包和无主题内容都要能继续使用。

## 6. 交付顺序和复查重点

以下按立项时的 DV 差距组织验收。视觉任务的具体字段、尺寸和用例在[视觉专项 §3–§5](aiws-base-controls-visual-todo.md)。下表是跨专项验收点。

| 顺序 | 涉及的主项和专项 | 交付时看什么 |
| --- | --- | --- |
| 1　先读清一天 | B1、B3–B4、B24，V01–V04 | 无插画也能看懂 D5 两家白天的去向、共同晚餐和待定项。筛选全部 → 甲 → 乙 → 全部得到 5 → 4 → 2 → 5 条，晚餐始终一条。电脑可回原表编辑。 |
| 2　主题和素材随包 | B14–B17、B20–B22，V05–V06、T01–T02 | 京都和墨西哥用同一套控件。关图、缺图、断开原型目录仍能读。插画切回实地路线能看到真实分段。新实例和旧实例主动应用分别验收。 |
| 3　从阅读回到协作 | B5–B6、B9、B11–B13、B19、B24，V07–V09 | 改晚餐后另一人看到更新，关联订单提示复核。原便签、人工正文、已选照片和实际足迹保留。受限原件不因多一处展示而泄露。 |
| 4　复用与回归 | 以上改动涉及的控件、模板和打印 | 普通活动议程、空白旅行、旧包、克隆和导入各跑一次。确认无样例记录、无多余共享提交，控件可以脱离 Team Trip 使用。 |

普通活动的“场次”用例覆盖参数和读视图。创建者投影、人员、引用、快捷表单和阅读区域可在没有旅行模板的工作区使用。详细用例见[本轮验收记录](aiws-base-controls-acceptance.md)。

## 7. 验收和证据

### 7.1 已有记录

- [Team Trip 0.1.8 验收](aiws-team-trip-acceptance.md)在独立服务用 T1 跑过两成员分开选日、同一地点两次到访、并发建 Day 1、午餐讨论与确认、重复上传、本人盖章、D0 改期和回忆页重开。另有导入与克隆、受限原件和缩略图的检查。命令、截图、复测及失败项以原记录为准。
- [视觉专项 §1](aiws-base-controls-visual-todo.md)记录真实 DV 墨西哥行程的桌面和手机模拟视口。D5 用于看分组与共同晚餐，D8 用于看地图与步行分段。新样式的浏览器回归与原 DV 截图分开记录。
- [本轮验收记录](aiws-base-controls-acceptance.md)列出新版本的隔离工作区、浏览器和后端测试，另列需要在真实设备与 DV 上核对的项目。

### 7.2 按原验收编号找用例

| 组 | 复查入口 | 本组要守住的行为 |
| --- | --- | --- |
| 1　参数 | `activity-template.spec.ts`、`team-trip.spec.ts`、`A/controls/stops_test.ts`，V03 | 甲切 D2，乙仍在 D1，工作区共享版本不变。补快速切换、迟到结果和普通模板。链接、共享默认、本人选择和延迟回包见 `params.spec.ts`，运行取值见 Store 的许愿格测试。 |
| 2　引用和地图 | `A/core/tests/tree.rs`、`A/store/tests/tree_sql.rs`、`table-tree.spec.ts`、`map.spec.ts` | T1 的 i2、i7 共用 p1，一颗图钉有两次到访。i4 只有文字。另查联表、目标不可用和贴纸偏移重开。 |
| 3　讨论与日页 | [便签 §7](aiws-sticky-note-todo.md)、`sticky-note.spec.ts`、`team-trip.spec.ts` | 同一便签两处同步，删放置不删源。并发只建一页，重开保留人工补充。拒绝越权改结论。 |
| 4　待办 | [待办与日历 §7](aiws-todo-calendar-todo.md)、`todo-subtasks.spec.ts` | 转交、只看我的、父子独立、“不适用”结束、已结束不提醒。 |
| 5　相对时间 | `A/core/tests/reldate.rs`、`A/store/tests/reldate_vectors.rs`、`calendar-relative.spec.ts`、TR07 | 未定基准日保留 D1 上午。D0 从 2027-03-24 改至 26 日，D1 随之从 25 日移到 27 日。没有多一份事件，实际发生时间保持原值。 |
| 6　素材 | [目录照片 §7](aiws-directory-photos-todo.md)、`A/server/tests/directory.rs`、`directory-photos.spec.ts` | 未评和零分分开。重试、回执丢失、原件拒读和挂载限制按专项验。 |
| 7　快捷入口 | `quick-form.spec.ts`、`footprint.spec.ts`、`A/store/tests/footprint.rs`、TR09–TR10 | 按权限显示入口，带入当前记录，足迹由本人确认，上传完成可回读。 |
| 8　外观 | `reading.spec.ts`、`print.spec.ts`、V01–V09、T01–T02 | 打印映射单独回归。阅读排版、装饰、深色、放大、无图和撤权按视觉专项复查。核对 URL 字体未随包分发及加载失败时的回退。 |
| 9　首页 | `A/store/tests/home.rs`、`team-trip.spec.ts` | 标签筛选、新进、刷新、有效与失效深链、设置回忆页后由另一成员重开。 |
| 10　兼容 | `A/server/tests/scene.rs`、`A/store/tests/scene.rs`、`scene.spec.ts`、`floating-block.spec.ts` | 旧内容读取、契约版本、预装、克隆、导入、手机主体失效回退与个人视图隔离。 |

### 7.3 还缺的实测

- [ ] 手机实机拍照、录音、软键盘和跨 Zone 成员登录。现有手机截图来自 Chromium 触摸模拟。
- [ ] 真实 Agent 建页和返回链接。现有证据覆盖手册命令、SDK 和人工建页。
- [ ] 大行程超过查询上限、跨时区夜航、受限资料在搜索、导出和 Agent 上下文中的可见范围。
- [ ] 已安装节点升级、缺失对象与完整撤权流程需在现场复查。本地已验证旧模板导入、素材缺失降级和地图贴纸撤权重开。国际化结果见[本轮验收记录](aiws-base-controls-acceptance.md)。

## 8. 其他清单负责的范围

- [团队旅游模板](aiws-team-trip-template-todo.md)负责 Plan、预订与费用、同行者、筹备、候选、日页和回忆页的业务编排。模板新版本及是否迁移旧实例由该专项跟进。
- [场景模板](aiws-scene-template-schema-todo.md)、[工作区克隆](aiws-workspace-clone-todo.md)、[组成员登录](aiws-group-did-login-todo.md)各自维护向导、复制和身份流程。主清单跟进基础控件在这些流程中的兼容性。
- 视频自动剪辑、个人年度足迹、开放报名和附近发现沿用原范围，未列入本轮基础控件工作。

## 9. 原 Q1–Q12 的处理结果

“专项已定”可以追到原答复。“按实现”记录现在运行的行为，保留原选项字母方便查旧稿。后者不代表 owner 逐题作过答复。

### 9.1 有现行做法的十项

| 原问题 | 处理结果 | 来源与边界 |
| --- | --- | --- |
| **Q1 参数作用域** | 按实现取 a，声明在画布，选择归个人。 | B1、TR03。D0 之类的共享事实由表数据提供。 |
| **Q2 相对今天** | 按实现接近 a，查看条按基准日、时区和当前时刻找当前或下一站。 | B1–B2、`atScheduleTime`。普通条件未加 `$today`。相对基准日的 `D-3` 与“今天减三天”含义不同。 |
| **Q3 地图取地点** | 按实现取 a，增加可选 `stops`，地点和到访分开。 | B14、TR04。同地可复访，仍可单独使用地点表。 |
| **Q4 相对日程** | 专项已定要做投影。实际最接近 b，通用相对日期加普通表字段映射。 | [待办与日历 Q1、Q2、Q7、Q8](aiws-todo-calendar-todo.md)及 TR07。未新增 `buckyos.plan@1`，也不批量写绝对事件。 |
| **Q5 人员字段** | 按实现取 a，`person` 支持 `multiple`，内容格式 1.2。 | B6、`A/core/src/value.rs`。SQL 已提供创建者和创建时间。 |
| **Q6 讨论存放** | 专项已定 b，扩展便签，复用批注和回复。 | [便签专项开头及 Q7](aiws-sticky-note-todo.md)。撤下 `buckyos.thread@1`、独立讨论卡和富文本内插入。 |
| **Q7 当日文档** | 按实现取 a，固定日的活视图与手写内容分开。 | B24、TR08。并发看同一页，不覆盖正文。快照与三方合并已移出当前排期。 |
| **Q8 评分口径** | 专项已定 a，两种都给。平均分只计实评，零分有效。无人评分时 `count=0`、`avg=null`。总分把当前成员中的未评者每人计 3 分。 | [目录照片 Q2](aiws-directory-photos-todo.md)。精选墙自动填充默认按 `total`，按平均分筛选使用未舍入的 `avg`。 |
| **Q9 首页入口** | 按实现取 a。正常新进优先可读默认页。刷新、未设或默认页不可读时取个人上次可读页，再取首张可读页。 | B23、TR02。有效深链优先。失效深链提示后先找可读默认页，再回退。 |
| **Q11 地图与缩放** | 按实现取 b，互联网地图加内部贴纸。 | [京都故事 Q16](site-group-trip-story-todo.md)明确先用瓦片，TR04 已有投影。无需等两版底图原型再开工，跨 Block 锚定仍见 B15。 |

### 9.2 2026-12-13 补充确认的两项

| 原问题 | Owner 决定 | 实施范围 |
| --- | --- | --- |
| **Q10 字体来源** | 选 b。为控制模板大小，允许模板作者通过 URL 导入字体。 | B21、V05。模板保留 URL 引用，外部字体按需加载。默认使用系统字体，离线或加载失败时保证可读。 |
| **Q12 段落作者** | 选 a。第一期显示独立 Block 的创建者和便签、回复的作者，段落级署名后置。 | B11、V08。保留便签现有署名，普通 Block 可选显示创建者。本期不做 Loro peer 到段落作者的映射。 |
