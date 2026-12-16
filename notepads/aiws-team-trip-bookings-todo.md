# Team Trip 预订页 TODO · CYFS 订单与 AIWS 树形卡片

2026-12-15 · 待实施 · [交互原型](https://team-trip-bookings-kansai.supportivelemon7.chatgpt.site) · [手机对照图](#原型对照)

**手机打开「预订」后，从上到下是可编辑的预订备注、树形订单卡片、订单相关待办。** 在同一页查凭证、展开子单、改状态和转交负责人。保留原有预订核对、行程关联及记账功能。本页更新[模板 TODO 的预订布局与 TR07](aiws-team-trip-template-todo.md)和[手机布局 M5](aiws-team-trip-mobile-todo.md)中预订默认全屏的约定。

**订单使用 CYFS-NDN 的 `OrderObject`（`cyorder`）。列表必须走 AIWS Table 的 `cards` 模式。** 先用已有字段映射、树表、表单和主题实现，再把缺口补进通用卡片能力。Team Trip 只配置展示、关联和业务规则。禁止在 `journey` HTML 中再画订单列表、另建专用订单控件，或在 Desktop 按模板名、表名分支。以信息层次、操作和数据正确性验收，允许与原型有视觉差异。

原型已用 AIWS 的卡片字段解析、表单配置和 SDK 树操作，卡片渲染与持久化仍由原型自己完成。正式版沿用 `TableEditor → TableCards → CardContent`，通过工作区会话读写。P0 的订单映射与 P1 的通用卡片可并行，P2 接入模板，P3 验证升级和回归。

核对基线为 `buckyos@04901b55b` 加当前工作树（[Team Trip 0.1.25](../src/tools/buckyos-agent/aiws-packages/team-trip/app.json)），同级仓库 `cyfs-ndn@00817b5` 和 `buckyos-websdk@92577a1`。下文的新增字段和配置均为实施建议。

## 现状与改动位置

| 入口 | 当前实现 | 本轮要做 |
| --- | --- | --- |
| [模板 make.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) | `page-bookings` 是自由画布，`bookings-1` 在手机上为 `primary`。另有 `coverage`、`coverage-1`、`expenses-1`、`bookings-todos` | 保留页面、数据源和入口 ID，切为 `flow`，移除主体块的全屏占位，核对和费用仍可达 |
| `BOOKINGS`、`CONFIGS.bookings` | 普通表，已配 `order` 表单与 `summary + compact` 默认卡，缺少树声明、标准对象关联、提示、图片和附件 | 给原表增加协作字段与标准对象映射，预订 Block 默认用单列图文卡，保留网格视图 |
| [AIWS 标准表](../src/frame/aiworkspace/schemas/standard-tables.md) | 目前有待办、日历、地点、足迹四类。CYFS 已定义订单，AIWS 尚无内建的 `buckyos.order@1` | 复用现有标准对象校验和表投影模式，不能假定填上一个 `schema_id` 就具备订单读写能力 |
| [核对与计费](../src/tools/buckyos-agent/aiws-packages/team-trip/src/bookings.js)、[预订面板](../src/tools/buckyos-agent/aiws-packages/team-trip/src/panel.js) | `bookingNeeds()` 从需预订行程出发，`totals()` 已处理同单同币实付去重。`bookings-todos` 当前显示整张 `todos` | 增加父子金额规则、订单待办关联和跳转，维持筹备页与预订页一致 |

## P0 · 让标准订单在 AIWS 中可用

- [ ] **用真实对象跑通绑定。** 以同级仓库 `cyfs-ndn/doc/CYFS Protocol/CYFS 标准对象.md` §19、§21 和 `src/ndn-lib/src/prodobj.rs` 为准。参照 `buckyos-websdk/src/aiws_event_record.ts` 做可复用的订单映射。用 `src/record_objects.ts` 的 `ndn.orderObjectFromJsonChecked` 校验并取得 ObjId，使用 `ndn.recordKey(ndn.OBJ_TYPE_ORDER, order)` 识别同一订单。服务端接收时用 `OrderObject::from_json_value_checked` 复核。交付至少一条用户可执行的「关联已有订单」路径，允许绑定已建预订行或从授权对象创建一行，展示拟共享字段并确认。无需代订、付款或抓取网站。
- [ ] **区分三种标识。** `order:<site>/<order_id>` 标识商家订单，ObjId 标识内容版本，`bookings.record_id` 稳定承接行程、待办、费用和深链。保留可按权限回读的原对象和来源版本。建议在受限来源记录中引用目标预订行，按实例及授权来源去重。再次导入同版本不增行，同身份新版本更新来源并给出差异，保留用户填写的标题、日期、负责人、提示、父子关系和关联。防止旧版本覆盖新版本，取消或冲突时不留下半条关联。
- [ ] **允许先记待订项。** 标准对象要求真实 `site`、商家 `order_id`、下单日 `placed_on`、来源 `status` 和 1–100 条合法 `items`。尚未拿到商家单号的预订意向、纯组合行和历史手工行可先在 `bookings` 中协作，后续原位关联。不能用行 ID、标题或「已订」状态编造商家单号。关联后可回看授权原单，编辑协作信息不改写原对象。

| 标准对象中的事实 | 团队表和卡片的处理 |
| --- | --- |
| `items[].name`、`quantity`、`image` | 可建议标题和封面，确认后仅投影可共享内容。商品数量不推算出行人数。`items[]` 不自动拆成子订单 |
| `placed_on`、`status`、`buyer`、`notes` | 分别保留下单日、商家状态、买方、下单留言。服务日期、办理进度、负责人、旅行提示独立编辑。来源取消或退款提示复核，不直接推断全团已订或已退款 |
| `total`、`charges`、`payments`、`refunds` | `total` 是可选实付总额。记账开启且用户确认后才映射至 `paid`。按 ISO 币种最小单位精确换算，禁止固定除以 100。保留缺失与 0 的差别，明细不得重复相加 |
| `documents[].object`、`items[].image` | 标准子对象是 `cyfile` 文件。凭证与封面分开授权，保留原单的文件引用。用户补传的附件挂到协作行，不篡改原单 |

- [ ] **明确授权边界。** 复用 [AIWS 资源与引用规则](../src/frame/aiworkspace/core/src/value.rs)和现有受限目录。原单可达 64 KiB，AIWS 的 `json` 格限 16 KiB，`multiple` 仅适用于 `person`。共享行不塞完整对象、文件字节或含单号的身份键，不把裸 ObjId 当 `object_ref`。原件和关联放在受对应 ACL 保护的来源，卡片按记录批量解析当前用户可见的附件。先验证原件确实保存、可重读、不会因只存字符串引用而丢失，再开放绑定。
- [ ] **凭证默认私有。** 区分主动共享的材料与私人票据。未授权者看不到单号、确认码、付款信息、私链、文件名、缩略图、私有附件数及原件引用。仅隐藏列或按钮不能满足此要求。检查直接 URL、目录、搜索、导出、离线缓存、反向引用、`bookings-wish` 和 Agent 上下文。转交负责人不自动授权，撤权后关闭已有预览并清除可见缓存。无授权数据时仍能查看共享办理进度。

## P1 · 扩展 AIWS Table 的卡片模式

**先在没有安装 Team Trip 的普通工作区验收。** 用一张字段名不同的树表，通过配置展示同样的信息。卡片、网格、表单、筛选、选择、撤销和权限共用原表与查询结果。扩展位置参见 [cards.ts](../src/frame/aiworkspace/controls/cards.ts)、[tabledefs.ts](../src/frame/aiworkspace/controls/tabledefs.ts)、[TableEditor](../src/frame/desktop/src/app/aiworkspace/ui/table/TableEditor.tsx)、[TableCards](../src/frame/desktop/src/app/aiworkspace/ui/table/TableCards.tsx) 和 [CardContent](../src/frame/desktop/src/app/aiworkspace/ui/table/CardContent.tsx)。

- [ ] **让树卡保留显式的摘要布局。** 目前 `MappedCards` 遇树强制改为 `timeline`，`CardContent` 仅在 `summary` 下显示卡内日期。改为树上显式 `summary` 仍用摘要，`cardBands` 强制单列、维持父子顺序，宽屏也不把父子并排。现有行程时间线保持不变。树视图不启用分组，避开[树上禁用的 item_style](../src/frame/desktop/src/app/aiworkspace/ui/table/appearance.ts)。
- [ ] **先接现有字段。** 在 `bookings-1` 明确 `view.type = "table"`、`source_ref → bookings`。下面是使用现有配置键的目标起点，新增表字段见 P2。`expand_depth` 放在 Block 上。命名展示与 `order` 表单沿用表定义，复用字段映射、`cardLook`、列可见性和设备偏好。

```json
{
  "layout": "cards",
  "expand_depth": 1,
  "card": {
    "mode": "summary", "style": "media", "action": "open",
    "title": "title", "date": "date", "time": "service_time",
    "summary": "tips", "thumbnail": "cover", "status": "status",
    "appearance": { "accent": { "field_id": "status" } }
  }
}
```

- [ ] **再补可复用的展示角色。** 优先用字段 ID 配置，按字段类型显示和编辑。通用层只认角色、类型和绑定，预订状态、计费与行程规则留在模板。

| 卡片位置 | 已有能力 | 需要补齐的通用能力 |
| --- | --- | --- |
| 左侧 | `media`、`thumbnail`、`CardPicture` | 无图、失效或不可读时使用单选项图标或通用占位。允许沿用原生图片比例 |
| 中间 | 日期、时间、标题、摘要 | 用 `kind` 的选项图标标识类型，支持可选结束日期。单日、区间和未定时间分别可读。长标题和提示可换行，详情可读全文 |
| 右侧 | `status` 和摘要卡尾栏 | 映射人员 `assignee`、金额 `paid` 或 `quote`、币种 `currency`。状态有文字和图标，人员支持多人，金额注明报价或实付。窄屏可将次要字段移至下一行 |
| 底部 | 树折叠、记录详情与已有文件预览 | 提供按行绑定的授权附件列表入口，支持查看、添加和解除关联。多件可折叠为「附件 N」，无附件不占位。仅有 `has_children` 时用展开箭头，不能从已加载页猜子单总数 |

- [ ] **打通配置全过程。** 同步 `CARD_FIELDS`、`cardFields`、`CardSetup`、`bindDefinition`、`displayProblems`、预览、保存和中英文标签。当前 `setupCards` 被 `!asTree` 限制，放开树上可用的选项。列缺失、类型不符、被隐藏或记账关闭时，只省略相应内容，编辑器给出可修复提示。旧卡片定义、表默认值、Block 覆盖及个人偏好均可继续使用。
- [ ] **快捷修改复用原编辑器。** 点图文打开 [RecordPanel](../src/frame/desktop/src/app/aiworkspace/ui/table/RecordPanel.tsx)，点状态或负责人直接打开对应字段选择器，点金额定位到对应字段。点附件、折叠或勾选不误开详情，兼容长按与多选。沿用 [RecordForm](../src/frame/desktop/src/app/aiworkspace/ui/table/RecordForm.tsx) 的新建草稿、现有记录逐字段保存、写锁、版本条件、冲突与撤销。只读可展开和预览，越权写入不可用。允许原生全屏表单代替原型底部面板。
- [ ] **让长列表随页面滚动。** [FlowSurface](../src/frame/desktop/src/app/aiworkspace/ui/canvas/FlowSurface.tsx) 与阅读模式走不同路径。嵌入表目前有限高，映射卡的外层滚动依赖 `.aiws-reading`，[待办 Flow](../src/frame/desktop/src/app/aiworkspace/ui/controls/todo/definition.tsx) 默认高 480 px。补齐流式宿主的滚动容器、测量、虚拟化及分页，保留其他宿主原行为。展开子项、加载图、打开键盘、返回表单后保持滚动锚点。勿在一页嵌入三个独立滚动区。

## P2 · 接入 Team Trip 的三段流式页面

- [ ] **保留画布身份。** 在 [make.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 调整 `page-bookings` 和 `page-bookings-content`，保留 `interactive`、`context_actions`、权限及既有链接。参考 [Day 页](../src/tools/buckyos-agent/aiws-packages/team-trip/src/pages.js) 的原生块顺序。移除三段的手机 `viewport.fill`，用标准画布选择器、标题和返回操作。为「预订核对」`coverage`、「行程与订单」`coverage-1` 和记账开启时的「预算与实际」`expenses-1` 保留二级入口，复用现有 Block，打开再返回能回到原订单。
- [ ] **第一段，预订备注。** 增加一份 `buckyos.richtext` 和绑定它的 `richtext` Cell。空态提示用途，获授权成员点正文可直接输入，支持多行、即时保存、跨端更新和撤销。与向导补充需求、团队偏好及每张订单的提示分别保存。明确此处为团队共享内容。
- [ ] **第二段，订单表。** 在原 `bookings` 上增加可空的 `parent`（`object_ref`，`ref_purpose: "record"`，`ref_table: "bookings"`）和文本排序键 `order`，声明 `tree: { parent_field: "parent", order_field: "order" }`。加可选的 `end_date`、`tips`、图片引用 `cover`，接入 P0 的来源和附件。从「添加订单」打开现有 `order` 表单，支持换封面、选父单、关联原单和凭证。保留服务日、时间、类型、负责人、覆盖成员、手填成员名和五种办理状态（`to-book`、`partial`、`booked`、`cancelled`、`review`）。每行独立保存日期和状态，不套用行程的 `tree_date_field`。
- [ ] **用树表操作订单。** 复用 [TableTree](../src/frame/desktop/src/app/aiworkspace/ui/table/TableTree.tsx) 的快捷新增子项、换父级、移至顶层、防环和删除策略。新增子单预填父引用，生成独立行 ID，禁止沿用父单号、附件或已付金额。摘要默认收起子项，个人展开和筛选不写共享表。全部视图只统计顶层订单。按状态、负责人、标题与提示查找，匹配子单时带出祖先并可见，祖先不计入命中数。跳转到折叠子单时展开路径，清除临时筛选后恢复原视图。
- [ ] **第三段，订单待办。** 保留 `bookings-todos` 绑定的同一张 `buckyos.todo@1`。新增可空的 `todos.booking` 记录引用，指向父单或子单。`todos.parent` 仍只指父任务。用 [绑定查询](../src/frame/desktop/src/app/aiworkspace/ui/controls/data/records.ts) 筛选关联订单的任务。尚未下单的买票、订房及复核任务用显式预订分类保留。整理照片等与预订无关的任务仍在筹备页显示。复用 [TodoBody](../src/frame/desktop/src/app/aiworkspace/ui/controls/todo/TodoBody.tsx)，支持勾选、转交、改关联和点订单名返回原卡。
- [ ] **避免任务丢失。** 从卡片创建自动带入订单引用，从待办区快加或粘贴默认带预订分类，可再选订单。保留 `todo/doing/done/skipped`、`done_at`、期限及父子任务。改 D0 复用现有 `review-<record_id>`，新增、补关联或重开均幂等。移动、删除要基于完整可操作的树。删除订单时明确仅删父行或整支的影响，保留待办，解除失效关联并提示处理行程和费用，不能级联删除原单或凭证。

### 核对与记账回归

- [ ] **行程覆盖继续按关系表计算。** `prep-orders` 与 `coverage` 共用 `bookingNeeds()`。保留 `booking-links.item/booking/nights/confirmed_version` 和 `on.order` 的定位、展示动作。树层级不推导覆盖关系。验证零订单、一项多单、一单多晚、转交后部分出票、名单不可见、取消和改期。调整 D0 只移动计划，真实服务日不变，关键变化触发复核。
- [ ] **遵守记账开关。** [创建向导](../src/tools/buckyos-agent/aiws-packages/team-trip/src/creation.ts) 默认关闭记账，会裁掉 `currency/quote/paid` 及 `expenses-1`。关闭时同步裁掉卡片和表单的金额映射，不读取或订阅费用，不从原单旁路展示金额。开启时按币种分别统计报价、预算和实付，卡片优先显示实付，未填才显示明确标注的报价。旧行程没有开关时维持原逻辑。
- [ ] **明示计费归属。** 建议用可选的计费角色区分独立计费、组合汇总和已含在其他订单中的明细。原有独立单沿用当前口径。组合行只汇总，按独立商家子单计费。若父单已含往返两段，则只计父单，子行展示分摊。增删或移动子单时提示确认归属，不能仅凭层级改账。扩展 `totals()`，同笔费用经多晚关联、费用表和原单多次出现只计一次。不同币种不相加。

## P3 · 旧实例与验收

- [ ] **新建和升级分开验证。** [upgrade.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts) 在 `modern` 分支会提前 `submit`，两条路径共用预订页的升级计划。只给识别出的标准实例补字段、树、视图、正文与待办关联。旧订单保持顶层、原 ID、顺序、状态、成员、金额、ACL 和外部链接。旧复核任务只按可验证的行 ID 补关联。遇到自定义布局、字段冲突或改源时保留并报告。安装新版不自动改旧实例，先在副本上 `doc.prepare`，核对摘要及 `epoch/head_seq/acl_rev` 后再应用，二次运行零变更。
- [ ] **原型用例。** 在 390 × 844 从备注滑至待办。展开「关西往返机票」，去程 04.12、返程 04.16 独立可改，查看授权 PDF，转交一张子单，添加关联待办，切到另一位成员核对并点待办返回。父单 ¥8,480 含 ¥4,160 和 ¥4,320 两段，合计仍为 ¥8,480。再测两张独立单挂同一组合行。320 × 568、横屏和桌面验证长标题、多人、无图、多附件、空表、超过 32 行并跨分页，首末卡和待办都能到达。
- [ ] **对象与权限用例。** 给待订行关联一份有效的 `cyorder`，核对行 ID、父子关系、待办和行程链接不变。单张订单含两条商品明细时保持一行，两张有独立单号的子单可分别绑定。覆盖无单号、非法对象、同版重复、同身份换版、原件离线或撤权、旧版回放。验证 CNY 848000 分显示 ¥8,480，JPY 60000 显示 60,000 日元。回归六人只出票四人、转交后仍缺两人、两晚房费只算一次。两人并发改不同字段不相互覆盖，同字段冲突可恢复。纯浏览、筛选、折叠、定位不改变共享 `head_seq`。
- [ ] **通用测试。** 在同级 WebSDK 增加订单映射测试，对照 `tests/feed_record_objects.test.ts` 及 `cyfs-ndn/src/ndn-lib/src/record_tests.rs`。在 `src/frame/aiworkspace/controls/` 运行 `deno test --allow-read cards_test.ts tabledefs_test.ts`。在 `src/frame/desktop/` 运行 `pnpm check`，用 `pnpm exec playwright test -c playwright.aiworkspace.config.ts` 覆盖 `table-defs.spec.ts`、`table-tree.spec.ts`、`flow-controls.spec.ts`、`todo-subtasks.spec.ts`、`offline-tree.spec.ts` 和权限场景。
- [ ] **真实模板验收。** 在模板目录运行 `deno run -A make.ts` 和 `deno test --allow-read bookings_test.ts planning_test.ts upgrade_test.ts`，核对生成物、版本和新包。用真实包及旧实例副本跑 [team-trip.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts) 和 [team-trip-upgrade.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip-upgrade.spec.ts)。将预订默认全屏的旧断言改为三段同滚，保留跨块定位、记账开关和 B07–B09。仓库根目录运行 `uv run python .github/scripts/check-aiws-layering.py`。附新旧对照图、标准对象样例、迁移预览和未测项。同步受影响的控件说明、SDK 与模板开发手册。

## 原型对照

以下是原型在 390 px 宽手机视口的演示数据，首张为整页长图。另见[编辑与添加子单](aiws-team-trip-evidence/bookings-prototype/edit.png)和[附件预览](aiws-team-trip-evidence/bookings-prototype/file.png)。本地离线版路径以 `buckyos/` 为起点，位于 `../.design-previews/trip-bookings-prototype/trip-bookings.html`。京都横幅、头像画风、票根虚线、圆角、间距和按钮位置均可随宿主主题调整。示例数据、浏览器本地存储和恢复示例入口不进入模板。

| 三段流式页面 | 展开去程与返程 | 快捷更新状态 |
| --- | --- | --- |
| ![备注、订单与关联待办](aiws-team-trip-evidence/bookings-prototype/start.png) | ![机票的两个子单](aiws-team-trip-evidence/bookings-prototype/open.png) | ![从卡片选择状态](aiws-team-trip-evidence/bookings-prototype/status.png) |
