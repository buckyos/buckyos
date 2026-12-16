# AIWS Table Card TODO · 什么时候用配置，什么时候写 render

2026-12-15 · 已实现，见[对照与验收记录](aiws-table-card-renderer-results.md) · 设计基线 `buckyos@a6a995fea`。接续 [Table 内核与扩展 E3、E7](aiws-table-extension-todo.md)。实际接口、使用范围和构建命令见 [SDK 文档](../sdk/zh_CN/app-aiws-extension.md#为摘要卡片编写-render)。

**简单的卡片要容易配，复杂的卡片要容易写。** 当作者用几行组件代码就能表达一次改动，却要学一套嵌套配置、条件和优先级时，应该让作者直接写 `render`。同样，如果只想换个颜色就得建包、编译、安装，扩展入口也太重了。

## 1. 一条分界线

| 作者想做什么 | 优先用什么 | 判断依据 |
| --- | --- | --- |
| 改标题来源、选封面、调整圆角、按状态取色 | 内置 Card 配置 | 字段和属性能在设置面板里直接选择、预览、还原 |
| 收起底部操作栏，把金额放到状态旁 | 已有的 `actions: "menu"`、`amount_position: "status"` | 两个独立选项即可完成，普通用户不用写代码 |
| 同一张表里，交通像登机牌，酒店像入住凭证，门票有票根 | 单卡 `render(ctx)` | 记录类型决定内部结构，组件和普通条件语句更易读 |
| 按订单和费用核算预算，跨多行分摊或批量修改 | 表查询、业务逻辑或完整控件 | 单卡只消费当前行。算好的结果可以映射给卡片 |

**再加一个配置项前，先写出同一需求的最短用法。** 如果现有选项可以组合，直接复用。若一个常用选择能独立命名、默认值清楚、普通用户可在面板里改，保留配置入口。若需要描述子节点顺序、嵌套容器、条件分支、循环或事件脚本，优先给出函数样例。避免把 JSX 再翻译成一套用户手写的 JSON 语言。

保留已有配置。用 `appearance.shadow.cases` 按状态选一个值很合适。若每个分支都要定义一整张卡，改用组件。**选择依据是表达和维护同一需求的总成本，JSON 行数只作参考。** 多份渲染函数反复出现同一种排版时，再考虑把它提炼为内置样式，供普通用户直接选择。

## 2. P0 · 先验证作者写起来是否更简单

- [x] 用同一份模拟预订数据和同一张 Table Block 做三轮改动。沿用现有的字段映射、编辑行为和权限。新方案先做可丢弃的原型，暂不改持久化协议。
  1. **简单改动**。把金额挪到状态旁，操作收进右上角。保留原生设置面板，记录用户从打开设置到保存要做几步。
  2. **结构改动**。按 `kind` 为交通、酒店、门票写三种结构，其余订单用默认卡。对照一份能表达相同效果的配置草案和一份可预览的 `render`。一旦配置草案需要自创表达式语法，就记录原因，停止扩展语法。
  3. **二次修改**。换一位作者或 Agent，只让酒店子单隐藏封面、显示房间分摊金额，其他样式和行为都不变。检查改动能否局限在一个组件内。
- [x] 分别记录首次做出可用预览、再次修改、交付给另一工作区所需的操作、耗时和出错点。把字段绑定、CSS、构建、安装、信任确认和调试算进去。另记宿主需要新增的专用选项、面板分支和测试，避免把开发成本转嫁给 Table。
- [x] **通过条件**。第一轮仍可零代码完成。第二、三轮能在模板包内完成，Table 无需认识订单种类，也无需重新构建 Desktop。若函数写起来短、交付却更费事，优先缩短预览和安装流程。记录对照结果后再确定正式 API。

## 3. P1 · 只开放一条记录的内容

作者写熟悉的函数和 HTML 风格的 JSX。下面的 `row` 按角色取值，`Field`、`Amount` 和 `Action` 由宿主提供。示例将酒店作为特例，其他记录复用内置卡片。

```jsx
function render({ row, isChild, Field, Amount, Action, DefaultCard }) {
  if (row.kind !== "lodging") return <DefaultCard />

  return (
    <article className="stay">
      <header><Field name="date" /><Action name="more" /></header>
      {!isChild && <Field name="thumbnail" />}
      <h3><Action name="fold" /><Field name="title" /></h3>
      <footer>
        <Field name="status" />
        <Amount prefix={isChild && row.billing === "included" ? "分摊" : ""} />
        <Field name="assignee" />
      </footer>
    </article>
  )
}
```

- [x] **输入**。沿用 `card` 的标题、图片、金额等角色。允许扩展自己声明额外角色，如上例的 `billing`，绑定到可见且有读取权限的字段。明确必选和可选字段，提供只读的行值和必要的树上下文。用字段 ID 重绑，禁止逐行查询和隐式读整张表。
- [x] **输出**。JSX 在构建时转换为受控节点，运行时只返回可校验的元素、文本、样式类和原生组件引用。作者不用手写节点协议。样式限定在卡片内，支持主题变量和按卡宽响应。禁止把工作区提供的脚本或原始 HTML 直接注入 Desktop。
- [x] **原生能力**。抽出内置卡片和自定义卡片共用的金额、字段和动作实现。`Amount` 优先显示实付，含 0，缺失时用报价，都缺失时连同前缀一起收起。字段编辑、图片权限、折叠、详情和菜单由宿主处理。菜单按权限提供待办、附件和加子项。缺少必要的折叠或操作入口时，宿主补齐且不重复。
- [x] **外层保持稳定**。Table 继续负责查询、分页、排序、分组、选择、键盘焦点、树形顺序和虚拟滚动。组件只决定单卡内部排版。首个原型只接 `layout: "cards"` 的 `summary`，验证复用 `CardContent` 的看板仍隐藏分栏状态。暂不开放逐单元格脚本或替换整张表。

## 4. P2 · 让人和 Agent 都能预览、交付和撤回

- [x] 在 Card 设置里用当前记录预览内置卡和自定义卡。允许从现有映射生成最小函数样例，改完即预览，预览不写数据。切回内置卡时保留原字段映射和外观。已有配置无需迁移。
- [x] 评估复用现有扩展包的定义、版本、依赖、信任与安装机制。先试 `config.card.renderer` 引用工作区内的定义，源码和 CSS 随包管理。块级 `card` 目前整体覆盖表默认值，切换时需保留完整配置。覆盖另存展示、复制块、导出导入、角色重绑和旧端读取。
- [x] 在隔离环境执行纯函数，按可见行批量处理，禁止每行创建 iframe。限制运行时间、返回节点规模和外部资源。动作只能引用许可的宿主操作，点击时重新核对当前记录和权限。验证撤权后旧结果、图片和菜单及时失效。
- [x] 缺包、未获信任、版本不兼容、离线缺资源、超时或返回无效结果时，回退到可用的内置卡。单行错误只影响该行。作者能看到出错位置和原因，读者仍能打开记录。

## 5. P3 · 验收与交付

- [x] **配置回归**。无配置、表默认、块覆盖和个人设置照旧工作。关掉记账的行程隐藏金额。用 0 实付、有报价无实付、无金额、长标题和无图记录检查内置卡与自定义卡。
- [x] **交互回归**。在 320、390 像素宽度和桌面验证酒店展开、状态编辑、菜单、键盘选择和滚动定位。只读用户不能写入。酒店总价与子单分摊的业务汇总不随样式变化。
- [x] **性能与失败恢复**。同一批长列表对照内置卡，记录首屏时间、滚动掉帧、内存及运行实例数。快速滚动、协作更新、换样式和撤权时丢弃过期结果，检查行高重测和滚动锚点。故意让一行渲染失败，确认其余记录正常。
- [x] **可复用性**。再用一张字段 ID 不同的非旅行表验证绑定和内置组件。交付最小示例、P0 对照记录、SDK 文档、Agent 模板开发指南和自动化回归。根据对照结果列明哪些需求留给配置，哪些交给函数。

## 实施入口

- 字段映射与展示定义在 [cards.ts](../src/frame/aiworkspace/controls/cards.ts) 和 [tabledefs.ts](../src/frame/aiworkspace/controls/tabledefs.ts)。
- 设置与渲染从 [TableEditor.tsx](../src/frame/desktop/src/app/aiworkspace/ui/table/TableEditor.tsx)、[TableCards.tsx](../src/frame/desktop/src/app/aiworkspace/ui/table/TableCards.tsx) 和 [CardContent.tsx](../src/frame/desktop/src/app/aiworkspace/ui/table/CardContent.tsx) 进入。
- 隔离与信任机制参考 [现有扩展运行时](../src/frame/desktop/src/app/aiworkspace/ui/extensions/) 和 [AIWS 扩展指南](../sdk/zh_CN/app-aiws-extension.md)。单卡函数由 [Worker](../src/frame/desktop/src/app/aiworkspace/ui/table/card.worker.ts) 批量执行，返回节点按[单卡契约](../src/frame/aiworkspace/controls/cardRenderer.ts)校验。
- 优先扩展 [table-tree.spec.ts](../src/frame/desktop/tests/aiworkspace/table-tree.spec.ts) 和 [team-trip.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts) 的原生卡片用例。
