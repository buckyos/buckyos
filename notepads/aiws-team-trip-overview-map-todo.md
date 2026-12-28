# Team Trip「行程 Overview」手机地图模式 TODO

2026-12-15 · 待实现 · 基线为 [Team Trip 0.1.18](../src/tools/buckyos-agent/aiws-packages/team-trip/app.json) 工作树及最新版手机原型。

**点左下角地图图标，底图铺满整张画布。左上角大纲选范围，左下角看同行者或切回列表，右下角沿用 AIWS。** 地点按行程顺序编号，颜色表示哪一天，箭头表示去向。旅途中，已经走完的路段变淡。

交互改动限于手机上的 `page-itinerary` 地图模式及共用的大纲入口。首次打开仍显示行程列表，桌面仍将地图与列表并排。其他画布和普通地图保持原样。本页要求取代 `aiws-team-trip-mobile-todo.md` 的底部日期条方案，以及 `aiws-team-trip-plan-todo.md` P6 在本场景中的配色和跨日连线规则。

## 原型对照

| 全程 · 当前在第 2 站 | 左上角行程大纲 | 12/20 · 沿街步行 | 当前改为第 5 站 |
| --- | --- | --- | --- |
| ![全屏地图与左右两组悬浮按钮](aiws-team-trip-evidence/overview-map-prototype/overview.png) | ![全程、按天展开的地点及未安排](aiws-team-trip-evidence/overview-map-prototype/outline.png) | ![第 3 至 4 站之间的步行虚线](aiws-team-trip-evidence/overview-map-prototype/walk.png) | ![前四段变淡，后两段保持原色](aiws-team-trip-evidence/overview-map-prototype/progress.png) |

图取自工作区 `.design-previews/trip-map-prototype/source/preview.html`，用于对照交互。三天七站是示例。正式版从当前行程取数，沿用宿主的画布选择器、菜单、权限和在线状态。

## 1. 先让 AIWS 支持自定义大纲和地图全屏

- [ ] **可设置的画布大纲。** [左上角分栏按钮](../src/frame/desktop/src/app/aiworkspace/ui/shell/MainToolbar.tsx) 现打开 [PhoneCanvasTree](../src/frame/desktop/src/app/aiworkspace/ui/phone/PhoneCanvasTree.tsx)，默认列对象和标题。[现有 `aiws.outline()`](../src/frame/desktop/src/app/aiworkspace/ui/extensions/htmlRuntime.ts) 只读。先在 [扩展桥](../src/frame/desktop/src/app/aiworkspace/ui/extensions/bridge.ts) 与宿主补通用的注册、更新、清除和节点激活回传。节点支持稳定 ID、标题、副标题、颜色、选中态和子项。展开与点选分开，选日不会触发通用对象定位或退出地图全屏。
- [ ] **隔离与回退。** 注册仅对当前工作区、画布和有效控件实例生效。实例销毁、切画布或撤权时清理，丢弃过期回调。未注册时显示原生目录。先验证通用画布的注册与回退，再由 Overview 的 `trip-bar` 注册行程大纲。检查宿主 API 版本声明，避免旧宿主升级模板后失去范围入口。
- [ ] **原生地图可铺到悬浮控件下方。** [模板布局](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 当前把上下延伸目标都设为 `overview-table`。[useFloating](../src/frame/desktop/src/app/aiworkspace/ui/canvas/useFloating.ts) 每侧只匹配一个目标，顶部还限定 HTML。让列表和原生 `places-map` 都能按当前全屏目标独立生效，保留已有单目标配置。底图延伸到四边，适配视野、标签、详情和触摸区域仍避开安全区与悬浮按钮。

## 2. 接入 Overview，去掉重复操作

- [ ] **地图与列表原地切换。** [trip-bar](../src/tools/buckyos-agent/aiws-packages/team-trip/src/bar.js) 继续发出 `map` / `table` 事件。同一位置在列表显示地图图标，在地图显示路线图标。切回或系统返回时保留个人筛选、展开项和滚动位置。显式定位某次到访时回到对应记录。
- [ ] **只从大纲选日期范围。** 在左侧抽屉按「全程 → 各日 → 未安排」展示。全程显示天数和地点数，各日沿用[行程列表的日期和标题](../src/tools/buckyos-agent/aiws-packages/team-trip/src/PlanController.js)，日期未定显示 D0、D1 等日序。展开可见站号、名称、时间和「当前」标记。点日期行切换范围并收起抽屉，点箭头只展开或折叠。点地点定位到该次到访并打开详情，跨日时同步切到目标日。重开时显示当前选中项。无安排、无日期、无坐标也能从大纲返回全程。
- [ ] **地图、列表和快捷操作共用范围。** 复用 [个人参数](../src/tools/buckyos-agent/aiws-packages/team-trip/src/overview.ts) 和 [日期及筛选逻辑](../src/tools/buckyos-agent/aiws-packages/team-trip/src/plan-model.js)。选日只用 `aiws.params.set({ day })` 更新 `all`、实际日期、`D<n>` 或 `none`，监听参数和数据变化。切回全程仅解除日期限制，保留成员、组、路线、活动类型和标签。大纲仍可切到其他日。
- [ ] **左下角只留头像和切换按钮。** 删除手机地图的整排日期色条、横滑与宽度计算、头像筛选面板里重复的全程和未安排按钮。保留同行者当前活动和非日期筛选。[样式](../src/tools/buckyos-agent/aiws-packages/team-trip/src/bar.css) 采用同一胶囊，头像和图标垂直居中，点击区高 44 px。收窄 `trip-bar` 的透明占位，空白处可拖地图。
- [ ] **右下角复用 AIWS 控件。** [快捷加号](../src/frame/desktop/src/app/aiworkspace/ui/canvas/QuickActions.tsx) 展开关联行程、上传照片或视频、记足迹、发起讨论。[状态行](../src/frame/desktop/src/app/aiworkspace/ui/shell/StatusSummary.tsx) 的机器人打开 Agent，绿点打开工作区状态，在线人数打开在线成员。左侧头像与切换图标对齐右侧状态行的水平中线，加号在其上方。在线成员与同行者各走原有逻辑。
- [ ] **精简地图自身界面。** 为 [MapBody](../src/frame/desktop/src/app/aiworkspace/ui/controls/map/MapBody.tsx) 增加仅本模式启用的显示配置。去掉地图自己的页头、页脚及其占位。隐藏路线计数、地图内新增按钮、缩放/适配/定位按钮列、常驻「按顺序导航」和步行汇总。保留手势平移、双指缩放、双击放大、选范围后自动适配和角落地图署名。地点导航、步行详情和重试可从相应地点或路段详情进入。

## 3. 按到访顺序画路线

- [ ] **先给全程编号，再按日显示。** 大纲、列表和地图共用 Plan 的日期、树中手排顺序和备选项选择结果。按当前成员与路线等条件生成全程到访序列，再按所选日期截取。忽略仅作上下文的父行。按到访编号，同地二访保留两个序号，点重叠标记可选具体到访。显式交通段与相邻活动共享的端点只计一次。
- [ ] **一天一种颜色。** 日色按稳定的行程日键分配，大纲、编号、地点图标、连线和箭头一致。切单日不换色、不从 1 重新编号。跨日段跟随到达日。地点名靠边换位，拥挤时优先保留站号和当前标记。
- [ ] **逐段决定连线。** 调整 [projectViewStops](../src/frame/aiworkspace/controls/map.ts) 和 [RouteLines](../src/frame/desktop/src/app/aiworkspace/ui/controls/map/RouteLines.tsx)。优先使用显式交通段，一段有记录不会压掉同日其余相邻连线。非步行画实线弧，空间允许时在线上标注已知交通方式图标。只有先后顺序的连接按示意弧处理，不虚构交通工具或里程。全程可连接同一条连续行程的相邻两天，单日只画日内段。遇到并行分组、缺失坐标或不确定的衔接就断开，避免跨过缺口误连。
- [ ] **步行只画真实路网虚线。** 复用 [已准备的路径](../src/frame/desktop/src/app/aiworkspace/ui/controls/map/usePreparedWalks.ts) 和 [步行规划](../src/frame/desktop/src/app/aiworkspace/ui/controls/map/useWalkingRoutes.ts)。核验 `walk` / `walk_asset` 与起点出口、途经点、终点入口是否匹配。无有效路径时保留端点，在详情提示待规划或失败，不用直线冒充。弧线和步行虚线都沿实际绘制方向放箭头，缩放后仍指向下一站。
- [ ] **从地点详情设置当前活动。** 点标记只看详情，显示序号、名称、日期时间、到达方式和可用的步行距离。按权限复用[设为我的当前活动与清除](../src/tools/buckyos-agent/aiws-packages/team-trip/src/organize.js)。沿用 [scopedCurrent](../src/tools/buckyos-agent/aiws-packages/team-trip/src/planning.js) 的本人 → 所属组 → 全团优先级。由模板解析 `trip` 的 `summary.status` 和 `current_activities`，把结果传给地图。宿主不写死旅行表名。
- [ ] **只在「在路上」淡化。** 当 `status = travel` 且进度明确时，抵达当前站及之前的线和箭头降至原型的约 23% 不透明度。当前站加光圈与「当前」，后续路段保持原色。若当前活动是交通段，保留正在走的这一段。用完整行程序列判断进度，切日不改变进度。清除后按优先级重算。无有效指针或多组冲突无法判定时，不猜测完成范围。选日、定位、按计划推测和打卡都不自动推进，设置当前活动也不改旅行阶段。

## 4. 验收与交付

- [ ] **七站样例。** 按图打开全程，三种日色、七站、六段均可辨认。第 2 站为当前时仅 1 → 2 淡化。大纲选 12/20，仅见第 3、4 站与橙色步行虚线。回全程将第 5 站设为当前，前四段变淡，5 → 6 和 6 → 7 保持原色。切回筹备状态全部恢复。
- [ ] **手机实测。** 覆盖 320 × 700、390 × 844、844 × 390 横屏及深浅色。确认四边无空白、无日期条、左右中线一致、浮层不遮挡关键操作。依次测试右下角四个入口、返回列表再进图、空日、重复到访、混合交通、步行路径失效和离线重开。
- [ ] **协作与回归。** 两人独立选日和分组，复测墨西哥 D5 分组并行与共同晚餐、D7 空态。纯浏览前后共享 `head_seq` 不变。只读成员不能设置进度。分别验证新建模板和旧实例升级副本，保留已有行程、权限和自定义布局。
- [ ] **更新测试。** 在 [team-trip.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts) 与 [trip-bar.spec.ts](../src/frame/desktop/tests/aiworkspace/trip-bar.spec.ts) 替换旧日期条、地图顶边避开标题、常驻导航按钮的断言。在 [map_test.ts](../src/frame/aiworkspace/controls/map_test.ts) 覆盖编号、跨日、断点、逐段补线和进度。回归 [Desktop 测试目录](../src/frame/desktop/tests/aiworkspace/) 下的 `mobile.spec.ts`、`extensions.spec.ts`、`floating-block.spec.ts`、`map.spec.ts` 和 `quick-form.spec.ts`。
- [ ] **实现后交付。** 运行 [AIWS 分层检查](../.github/scripts/check-aiws-layering.py)，核对扩展接口和模板开发手册。在模板包目录运行 `deno run -A make.ts`，检查版本递增、清单和生成物。核对 [升级脚本](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts) 的旧绑定。在 `src/` 下运行 `uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'`，[打包](../src/frame/desktop/tests/aiworkspace/pack-trip.py)后用 `buckyos pikg info` 核对新包，在真实模板上重跑手机用例。
