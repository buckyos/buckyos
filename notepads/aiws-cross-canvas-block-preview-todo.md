# AIWS 跨画布全屏查看 Block TODO

2026-12-14 · 预研完成，功能待实现。核对基线为 `buckyos@000cb6fa1`、`buckyos-websdk@dece540`。以下接口、范围和分期为建议。

**人在画布 A，临时全屏查看同一工作区内画布 B 的一个 Block，关闭后继续在 A 原处操作。** 目标无需预设 `viewport.fill`。例如在 Team Trip 的行程地图上点「查看订单」，显示预订画布里的订单表和对应记录。先关订单详情，再关预览，仍能看到原来的日期、家庭筛选、地图中心和缩放。

## 1. 预研结论

同一工作区已有共享的会话、大纲和按 ID 读取的能力。在线预览普通表格未发现架构性阻碍，可以从前端实现。需要把**当前画布**和**正在查看的 Block 所属画布**分开处理。

| 现有路径 | 直接复用时的影响 |
| --- | --- |
| [内部跳转](../src/frame/desktop/src/app/aiworkspace/ui/shell/WorkspaceShell.tsx) `openEntity` | 找到 Block 的祖先画布后写入 `surface:active`。切换会重建画布视图，A 的临时状态可能丢失。 |
| [画布全屏](../src/frame/desktop/src/app/aiworkspace/ui/canvas/fullscreen.ts) `showFullscreen` | 选择按父画布保存，受直属关系、设备及 `fill` 限制。退出恢复的是 B 上的主体或 B 的画布。 |
| [单控件页](../src/frame/desktop/src/app/aiworkspace/ui/controls/data/ControlPage.tsx) 与 [展开](../src/frame/desktop/src/app/aiworkspace/ui/phone/ExpandView.tsx) | 可复用控件正文和标题行。单控件页会替换画布，展开数据源可能丢失 Block 自己的视图，部分编辑器默认允许写入。 |

### 临时原型的证据

在本地 Vite 中临时给 `WorkspaceShell` 加了预览入口。用独立 AIWS 服务、临时工作区和只读成员，在 A 的流式页上覆盖 B 的普通表格。表格没有 `viewport` 配置。原型使用 `StandardTableEditor`，传入原 `cellId` 和 `readOnly`，保持 A 挂载。未改服务或共享布局。原型和测试仅用于预研，未纳入产品代码。

**发现一处可复现的参数问题。** 从 `?id=from&p.session=1` 进入 A，B 的 `session` 默认值为 2。最初 B 错误显示了早场，实际 `table_view` 请求带了 `session=1`。[入口页](../src/frame/desktop/src/app/aiworkspace/standalone/StandalonePage.tsx) 消费目标后删除 `id` 和 `block`，仍保留 `p.*`。[参数解析](../src/frame/desktop/src/app/aiworkspace/ui/controls/schedule/params.ts) 延迟读取地址时可能拿不到目标，`linkValue` 此时会对其他画布的同名参数生效。原型保留入口画布 ID 后，B 显示晚场，A 仍选中早场。此修正仅在原型验证。

原型最终通过 4 组 Chromium 测试。桌面按 Esc 和手机模拟器点标题栏返回均保留了 A 的原 DOM、滚动位置、参数和加载后的地址，手机还能打开并关闭记录详情。另两组覆盖了无 `p.*` 时使用默认值，以及预览中撤销 B 数据源读取权后清除内容、重开仍不可见。单纯查看前后 `head_seq` 不变。尚未验证真实 App、离线副本、可写账号的全部操作和其他控件。

## 2. 实现清单

下文 `D/` 指 `src/frame/desktop/src/app/aiworkspace/`，`T/` 指 `src/frame/desktop/tests/aiworkspace/`。

### P0 · 先交付跨画布只读表格预览

- [ ] **独立入口。** 在当前 `WorkspaceShell` 的 `WorkspaceUi` 提供窗口内动作 `openFullscreen(blockId, options?)`。从实体祖先取得 B，若调用者声明了画布则核对一致。先从指向表格 Block 的内部链接提供「全屏查看」，保留「打开链接」的跳转行为。显式「前往所在画布」才关闭预览并走 `openEntity`。旧 `#id`、`?id=…&block=…`、`page=control`、`reveal` 的语义保持不变。
- [ ] **保持 A。** 预览层和画布共用当前 store 与 session。只挂载目标正文，保留 A 的组件、视口、选中、滚动、阅读模式和已有全屏主体。打开和关闭均不写 `surface:active`、`placement`、`reading`、浏览器地址或历史，不模拟 `A → B → A`。首版只开一层，重复点击或切换目标只接受最后一次请求，关闭后丢弃迟到结果。
- [ ] **参数归属。** 在入口消费地址前把 `p.*` 与目标画布一起保存到当前窗口。未指定 ID 时绑定实际进入的首张画布。处理后续链接和 `popstate`，避免沿用旧目标。B 按自己的 Block ID 解析个人参数、默认值、字段、排序、筛选和主题。只传源表 ID 会丢失视图。参数解析失败时显示不可用，不能退回整表。
- [ ] **权限和内容失效。** 打开前按当前用户校验 B、直属 Block、实际数据源与必要绑定，拒绝已删除、`path_only`、不可读及归属不符的目标。订阅大纲和 [`useAclRev`](../src/frame/desktop/src/app/aiworkspace/ui/permissions/aclData.ts)，权限变化时先移除旧内容再复核。目标移走、删除、换源、撤权或请求失败时清除详情与旧行，只提示「无法查看此内容」。A 也失效时沿用现有画布回退逻辑。
- [ ] **只读和事件隔离。** 复用 [标准表格编辑器](../src/frame/desktop/src/app/aiworkspace/ui/table/StandardTableEditor.tsx) 的 `size="fullscreen"` 和 `readOnly`。核对记录详情、上下文动作、批注、快捷键和写锁。预览不应触发写入或让操作落到 A 的内容文件夹。用 `inert` 和 `useOverlayMounted` 暂停背景交互，另行拦住 `CanvasView` 和 `WorkspaceShell` 注册的全局删除、粘贴、撤销等处理。关闭恢复触发点焦点。
- [ ] **逐层返回。** 桌面提供关闭按钮和 Esc。手机复用 [`usePhoneRow`](../src/frame/desktop/src/app/aiworkspace/ui/phone/titleRow.tsx) 的 `cover` 与系统返回，给标题栏和安全区让出点击范围。菜单、记录详情、预览依次关闭。覆盖层不得截获标题栏点击。预览期间收到新的显式导航或离开工作区时清理预览。
- [ ] **指定记录。** 可选 `record` 只定位 B 的当前可见结果，受权限、绑定及目标筛选共同约束。筛选外记录提示「当前视图中找不到这条记录」，保留筛选。检查 [记录定位](../src/frame/desktop/src/app/aiworkspace/ui/controls/data/focus.ts) 的等待队列和单监听者，按窗口及本次预览投递、取消，避免关闭后下次打开 B 弹出旧记录。

### P1 · 接入控件事件，逐类扩展渲染

- [ ] **让模板能声明预览。** 建议给现有 `open` 处理增加可选 `display: "preview"`。下例沿用 [Team Trip](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 的模板 ID 和绑定。只查看表格时可同时省去 `binding` 和 `record`。

```json
{
  "kind": "open",
  "display": "preview",
  "surface": { "entity_id": "page-bookings" },
  "destination": { "entity_id": "bookings-1" },
  "binding": "bookings",
  "record": "{{event.record}}"
}
```

- [ ] **兼容与校验。** 复用 [`check_open_targets`](../src/frame/aiworkspace/core/src/types.rs) 和 [`runHandlers`](../src/frame/desktop/src/app/aiworkspace/ui/extensions/events.ts) 的本工作区、直属关系、读取和绑定校验。在写参数、发送记录定位和跳转之前进入预览分支。明确拒绝预览与 `reveal`、写入式 `params` 混用。核对 `D/api/types.ts`、`D/ui/extensions/EventsForm.tsx`、模板 ID 重映射、SDK/CLI 与旧客户端行为。旧端可能忽略新字段直接跳转，模板启用前验证版本兼容。同步更新[扩展开发文档](../sdk/zh_CN/app-aiws-extension.md)和[使用说明](../doc/zh_CN/aiworkspace.md)。
- [ ] **逐类支持。** 参考 [`FloatingContent`](../src/frame/desktop/src/app/aiworkspace/ui/canvas/FloatingBlocks.tsx) 分派。地图、待办、日历复用 `DataFlow`，富文本和普通 Cell 复用 `BlockHost`，目录保留原视图。逐类确认只读约束再开放。`mode="view"` 下有更新权的用户仍可能勾选待办、修改地图或通过 [HTML 桥](../src/frame/desktop/src/app/aiworkspace/ui/extensions/bridge.ts) 写入。HTML、组合控件、嵌套节点另验运行权限、父布局和时限可见性。暂不支持的类型可显式选择「前往所在画布」。

## 3. 验收与回归

- [ ] 在 `T/` 增加跨画布预览用例，固定上述 4 组场景。再测同名参数、无 ID 的入口、个人筛选、窗口并存、关闭后重开、乱序响应及同表不同视图。记录用户状态和 `doc.commit` 请求，分别证明活动画布不变和查看无写入。
- [ ] 以有编辑权、仅查看、只能访问 A 的账号分别测试。覆盖初始拒绝、查看时撤权、目标移动或删除、离线重连和详情打开时撤权。确认不显示旧标题、记录和缩略图，背景不响应快捷键。
- [ ] 在 Team Trip 从全屏地图查看一笔订单，桌面、手机竖横屏及真实 App 分别验证逐层返回。关闭后仍停在原地图点位和筛选。再用普通跳转确认仍可进入预订画布。回归 `T/params.spec.ts`、`T/floating-block.spec.ts`、`T/phone.spec.ts`、`T/permissions.spec.ts`、`T/extensions.spec.ts` 和 `T/team-trip.spec.ts`。
