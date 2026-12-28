# Team Trip 移动端 TODO · 标准画布选择与 Overview 左下角控件

2026-12-13 · 待实现。以 [Team Trip 0.1.10](../src/tools/buckyos-agent/aiws-packages/team-trip/app.json) 和 DV Test 的「墨西哥圣诞之旅」为基线。本轮调整[上一版手机布局](aiws-base-controls-visual-todo.md)中的底部导航和常驻筛选条。

**换画布用顶部的标准画布选择器。只在 Overview 左下角筛选日程、切换地图和行程列表。** 其他画布把可用空间留给自己的内容。保留 AI Workspace 的通用导航代码，其他模板行为不变。

## 1. 手机上怎么用

打开 Overview，地图铺满可用区域。左下角只有一排紧凑的控件。点日期切换当天的点位，点「行程」原地看同一天的列表。想看预订时，点顶部「行程 Overview」选择「预订」。

参考 [Vacation Planner 的 Iceland Ring Road 示例](https://vacation-planner.app/vacation/sample-1797234737120?example=1&template=iceland-ring-road) 中的彩色分段、短标签和右侧 Plan / Map 按钮。示例链接失效时，可从[首页](https://vacation-planner.app/)的 Browse ready-made trips 选择 Iceland Ring Road。Team Trip 将这组操作放在**左下角**，首版建议按日分段，直接使用已有日程数据。

```text
        [ 行程 Overview ▾ ]             标准画布选择器

           地图或行程列表
            （主体区域）

  ━━━━━  ━━━━━  ━━━━━  ━━━━━
  12/22  12/23  12/24  12/25   [筛选] [行程]
```

示意图为地图模式。左侧日期可横向滚动，当前日突出显示。右侧在地图上显示「行程」，在列表里显示「地图」。窄屏时只滚动日期区，筛选和切换按钮保持可见。

## 2. 实现清单

- [ ] **M1　跨画布只走标准选择器。** Team Trip 停用「行程、地图、预订、Notes、照片」通用底栏，移除为它保留的空白。复用 [PhoneCanvasTree](../src/frame/desktop/src/app/aiworkspace/ui/phone/PhoneCanvasTree.tsx) 和桌面已有的画布选择器。筹备、Overview、预订、Notes、照片、已建 Day 页、回忆页及自建画布都按权限可达。地图和行程列表属于同一张 Overview。
- [ ] **M2　让手机直接进入已有的自由画布全屏布局。** 在 [make.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 复用 `places-map` 的 `fill: "primary"`、`overview-table` 的 `fill: "alternate"` 和 `trip-bar` 的 `role: "toolbar"`、`phone.anchor: "bottom-left"`。保留桌面地图和列表并排的能力及原坐标。优先在模板内完成，不新增导航协议、全局筛选栏或宿主里的旅行特例。
  - 注意 [CanvasView](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx) 在阅读态会停用浮动层。只清空 `reading.nav` 仍可能渲染底部操作区，且 [ReadingSurface](../src/frame/desktop/src/app/aiworkspace/ui/canvas/ReadingSurface.tsx) 的 `phone: "separate"` 依赖导航目标。检查模板生成的 `reading.regions`、`nav` 和默认打开路径。保留宿主的 `ReadingNav` 实现，不全局隐藏它。
- [ ] **M3　只在 Overview 放一个自定义控件。** 调整模板内的 [trip-bar](../src/tools/buckyos-agent/aiws-packages/team-trip/src/bar.js) 和 [bar.css](../src/tools/buckyos-agent/aiws-packages/team-trip/src/bar.css)。收起时显示一排日程分段、筛选和模式按钮，去掉顶部重复的日期下拉和常驻家庭按钮行。点分段选日，选中项滚入可见区。日期未定时显示 D0、D1 等日序。点「筛选」向上展开，可选全程、未安排、家庭、成员、路线和标签，保留当前行程、打开当日详情和清除筛选。收起后仍能看出筛选已生效。
- [ ] **M4　地图和列表共用筛选。** 沿用 [Overview 参数和过滤条件](../src/tools/buckyos-agent/aiws-packages/team-trip/src/overview.ts)、`aiws.params` 和 `map` / `table` 事件。切换模式、从地图点开站点、系统返回后，按钮文案都跟随实际显示的主体。日期和分组保持一致。查看操作只影响本人，不改共享行程或 Block 坐标。
- [ ] **M5　其他画布尽量用满屏。** 预订、照片优先展示订单、照片等主体，保持核对、费用和相册其他视图可达。Notes、Day 页保留流式滚动，筹备、回忆页保留各自的操作。检查 [pages.js](../src/tools/buckyos-agent/aiws-packages/team-trip/src/pages.js) 生成的 Day 配置和 [panel.js](../src/tools/buckyos-agent/aiws-packages/team-trip/src/panel.js) 中的 `nav()`，去掉重复跨页入口。无需在这些页面挂载日程筛选。保留固定日期、记录深链、拍照、足迹和便笺关联。

## 3. 验收

- [ ] **直接开新模板。** 在 390 × 844、320 × 700 和横屏 844 × 390 验证。新实例首次打开即见地图和左下角控件，无须手动切换画布模式或预先写入 `reading: null`。地图的「按顺序导航」、系统状态、快捷加号与控件互不遮挡，滑动日期不拖动地图，列表末条可点。
- [ ] **复现墨西哥 D5。** 选 12 月 24 日，切到「兜兜家」能看见新波兰科，切到「我们家」能看见 Las Estacas。两次切到行程列表都只有一条共同晚餐。再切回地图，选中日期和家庭不变。换到 D7 看已返程的兜兜家，空态可直接恢复全部分组。
- [ ] **跨画布。** 用标准选择器依次打开预订、照片和 Day 5，无底部导航、日程筛选及相应留白。Day 5 仍是当天内容。返回 Overview 后保留个人筛选。第二位同行者可独立选日，纯查看前后 `head_seq` 不变。
- [ ] **回归与交付。** 在 [team-trip.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts) 和 [trip-bar.spec.ts](../src/frame/desktop/tests/aiworkspace/trip-bar.spec.ts) 更新真实模板用例。另用 [reading.spec.ts](../src/frame/desktop/tests/aiworkspace/reading.spec.ts) 验证其他模板仍能用通用导航。实现后重跑 `make.ts`、提升模板包版本并核对生成物。新建与旧实例分开验收，旧实例先在副本上核对[迁移时保留的阅读配置](../src/frame/aiworkspace/store/src/template/migration.rs)，保护自定义布局和已有数据。
