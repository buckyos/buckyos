# AIWS StickyNote、StickyNoteWall 与 Team Trip Notes 画布 TODO

2026-12-15 · 待实现 · 基线 `04901b55b` 及当前工作树 · [Team Trip 0.1.24](../src/tools/buckyos-agent/aiws-packages/team-trip/app.json) · [交互原型第二版](https://team-trip-sticky-wall-mx.supportivelemon7.chatgpt.site)

**一张便签是一条讨论。** 手机打开 Notes 直接看到两列便签。点右下角「＋」发帖，点便签看全文、回复。长按拖走一张，松手固定，其他便签原地不动。新帖优先填空位。**左上角保留便签目录和搜索。左下角不放头像或按钮，标题也不提供「讨论列表」切换。**

按 **P0 改单张 → P1 做 AIWS 内置墙 → P2 接 Team Trip** 的顺序交付。前两步在空白工作区独立验收。沿用[单张便签 TODO](aiws-sticky-note-todo.md) 的单输入框、显式放置和记录关联规则。本轮更新其中 Q2 的控件方案及[手机布局 M5](aiws-team-trip-mobile-todo.md) 的 Notes 展示方式。下文用 `StickyNoteWall` 指原型中的 `StickyNotesWall`，只注册一个控件。

## P0 · 修改现有 StickyNote

- [ ] **共用一条讨论。** 保留 [内置 `note` Block](../src/frame/desktop/src/app/aiworkspace/ui/blocks/builtin.tsx) 的 v2 写入和 v1 读取。`buckyos.cell.source_ref` 指向 `buckyos.annotation`。内容、作者、样式、投票和结论随原讨论共享，位置属于每个展示 Cell。同一帖若同时展示在墙上和每日页，编辑、回复和计数两边同步，拖动只改变墙上的位置。
- [ ] **给单张增加墙内展示。** 在 [Card](../src/frame/desktop/src/app/aiworkspace/ui/notes/Card.tsx) 和 [Looks](../src/frame/desktop/src/app/aiworkspace/ui/notes/Looks.tsx) 复用纸面、图钉、胶带和自定义样式。按原型显示短首行、正文摘要或配图，底部放作者头像、名字、喜欢和回复数。长文截断后可点开读全。装饰角度按稳定 ID 计算，装饰图钉与用户固定位置的标记分开。回归现有自由画布、流式页与打印。
- [ ] **快速写帖。** 扩展 [Composer](../src/frame/desktop/src/app/aiworkspace/ui/notes/Composer.tsx)，手机用底部面板，桌面用弹窗。单输入框自动聚焦，短首行可作标题，仍只保存一份正文，六种纸色、单张配图和「贴上墙」直接可用。保留关联记录、投票、提及和现有通知开关，明确显示是否通知所有人。同步调整现有正文非空校验，允许仅配图，保留正文 4000 字限制。防重复提交，失败保留草稿。墙内发布后关闭面板并定位新帖。
- [ ] **复用讨论详情。** 点纸面调用 `showAnnotations(noteId)`，点回复数直达输入区。沿用 [Discussion](../src/frame/desktop/src/app/aiworkspace/ui/notes/Discussion.tsx) 的作者权限、左右气泡、编辑删除、投票和结论，用 [atTarget / tally](../src/frame/desktop/src/app/aiworkspace/ui/notes/model.ts) 统计文字回复。纯投票与点赞不增加回复数。键盘弹出仍能发送，关闭后回到原滚动位置。墙内详情另按当前 Cell 提供定位、固定或恢复自动排列。
- [ ] **补齐原型里的数据能力。** [内核的 validate_annotation](../src/frame/aiworkspace/core/src/types.rs) 目前限制允许的键，[发帖逻辑](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx) 也只写入现有字段。分别定义配图的授权资源引用、每人可撤销的一次点赞、清单项的稳定 ID 和勾选权限。覆盖纯图片帖、图片失效、两人同时勾选、撤权、导出与离线重放。复用已有资源上传与权限检查，避免把图片字节、共享点赞总数或原型的 localStorage 当作讨论数据。新增字段同步校验、类型、SDK、旧数据读取与测试。
- [ ] **P0 验收。** 扩展 [sticky-note.spec.ts](../src/frame/desktop/tests/aiworkspace/sticky-note.spec.ts) 和 [annotations.spec.ts](../src/frame/desktop/tests/aiworkspace/annotations.spec.ts)。验证普通画布发帖、改样式、贴到 Block、关联记录、取下、回复、改票和写结论。单张可独立使用，照片评论仍能复用回复气泡。

## P1 · 新增 AIWS 内置 StickyNoteWall

### 控件与讨论归属

- [ ] **注册可容纳便签的原生布局控件。** 建议用 `buckyos.container`，`kind` 取 `sticky-note-wall`。同步 [core.json](../src/frame/aiworkspace/controls/core.json) 的 `control_kinds`、`viewport_containers`、[contract.ts](../src/frame/aiworkspace/controls/contract.ts)、[控件目录](../src/frame/aiworkspace/controls/catalog.ts) 和 [Desktop 注册入口](../src/frame/desktop/src/app/aiworkspace/ui/controls/registerControls.ts)。[内核](../src/frame/aiworkspace/core/src/plan.rs) 禁止 `data_controls` 持有实际子块，墙应走有子块的分支。插入面板可直接新建空墙，内核与 UI 都校验仅接受直接子级 `note` Cell。
- [ ] **只列出明确放上墙的便签。** 从当前墙的可读子 Cell 取主帖 ID，按 ID 批量读源和回复。关联行程记录的主帖仍属于墙。其他墙、照片评论、记录上的独立批注、投票和回复都不会自动变成新卡。单墙避免同源重复展示，跨墙可引用同一讨论。撤权或删除后同时更新卡片、目录、计数和已打开的详情。
- [ ] **统一发帖和放置逻辑。** 从 [CanvasView 的 saveNoteDraft / placeNote](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx) 提取目标解析与放置逻辑。墙内「＋」直接指定当前墙，跨页快捷操作按目标画布配置解析默认墙。建议增加可选的默认墙引用，校验引用仍在目标画布下且有权写入，失效时提示并保留草稿。一次提交创建内容文件夹内的主帖、墙内的展示 Cell 及所需的跨页镜像。复用已有讨论时只增加展示。无墙的普通画布保持原路径，多墙时禁止猜第一面墙。区分移出墙、删除展示和删除整条讨论。回归内核的 `owns` 引用处理，删除一处不影响其他展示，移除最后一处涉及删除讨论时明确确认。
- [ ] **接入多种宿主。** 在 [共享布局求解](../src/frame/aiworkspace/controls/solve.ts) 增加墙的分支，避免落入脑图布局。对接 [ContainerDefinition](../src/frame/desktop/src/app/aiworkspace/ui/controls/registry.ts)、[流式页](../src/frame/desktop/src/app/aiworkspace/ui/canvas/FlowSurface.tsx) 和 [全屏层](../src/frame/desktop/src/app/aiworkspace/ui/canvas/FloatingBlocks.tsx)。每个子 Cell 只有一份可交互渲染。手机按墙宽排两列，平板和桌面按可用宽度扩列，打印和导出可复现顺序与固定位置。

### 自动槽位与手动固定

建议复用 [slot 唯一校验](../src/frame/aiworkspace/core/src/types.rs)、[大纲中的 slot](../src/frame/aiworkspace/core/src/read.rs) 和 [tree.move / tree.place](../src/frame/aiworkspace/core/src/plan.rs)。先在普通工作区验证下表。槽位和固定坐标随工作区同步，布局只改对应的展示 Cell。现有 `moveNote` 会改讨论锚点，拖动时不能调用。

| 操作 | 建议的存储与可见结果 |
| --- | --- |
| 自动放置 | Cell 的 `payload.slot` 用 `s0`、`s1` 等稳定编号，`placement.x/y` 均为 `"auto"`，`w/h` 为正数。按编号从左至右逐行放置，回复、加载图片和删除其他便签都不重新编号。 |
| 首次拖动固定 | 松手时同父 `tree.move` 一次写入 `slot: null`、固定坐标和 `order_key`，带 `expect.rev = struct_rev`。原槽立即空出，重叠时新落下的纸在上层。 |
| 再次移动 | 已固定的 Cell 用 `tree.place` 更新位置。横向按墙内可移动宽度的比例，纵向按行距换算到统一逻辑坐标，显示时再投影。旋转、换设备或窗口缩放不写回屏幕像素，位置限制在可找回的范围内。 |
| 新帖、恢复与撤销 | 新帖取最早的可用空槽，跳过被固定帖大幅遮挡的格子，满时追加。固定时保留原槽号作为恢复提示，提示不占槽。恢复时若原槽不可用或无提示，另取空槽。一次 `tree.move` 写槽号和自动坐标。撤销遇到原槽被占时保留后来者，提示冲突并允许重新放置。 |

- [ ] **手势分流。** 轻点打开讨论，直接滑动滚墙，静按约 0.5 秒后抬起纸片并显示原位虚线。支持自由落点、重叠、边缘滚动、取消和松手撤销。电脑支持鼠标拖动与键盘微调。现有 `canMoveNote` 只放行手机自由画布上的非节点便签，须为墙内子块接入手势，避免触发外层平移、误点回复或拖动整面墙。拖动过程只预览，取消零写入。
- [ ] **权限与并发。** 墙面材质、搜索词、临时置前和滚动位置只影响本人。遵循 [own_note_block](../src/frame/aiworkspace/core/src/access.rs) 和父级权限，验证仅获 `comment` 的成员也能发帖及移动本人便签，移动他人便签要求相应结构权限。锁定、只读、撤权都应阻止越权操作。并发抢槽遇到 `SLOT_CONFLICT` 后重读再分配，避免重复主帖。移动同一张发生版本冲突时回显已提交位置。整墙「恢复自动排列」按权限执行，可撤销。

### 墙面与目录

- [ ] **参照照片墙铺满可用区域。** 复用[照片墙材质](../src/frame/desktop/src/app/aiworkspace/ui/directory/mobileAlbum.css)、[useFloating](../src/frame/desktop/src/app/aiworkspace/ui/canvas/useFloating.ts) 与 [FullscreenInsets](../src/frame/desktop/src/app/aiworkspace/ui/canvas/fullscreen.ts)。默认软木，可切亚麻、深灰。沿用宿主返回、画布选择、菜单和收起操作。右下角只出现一个发帖「＋」，点一下直达编辑器，避开 Agent、在线状态、通知、键盘和安全区。首末行及定位后的便签可完整点到。
- [ ] **便签目录是唯一的墙内列表。** 复用 [CanvasOutline](../src/frame/desktop/src/app/aiworkspace/ui/canvas/canvasOutline.ts) 和 [PhoneCanvasTree](../src/frame/desktop/src/app/aiworkspace/ui/phone/PhoneCanvasTree.tsx)。列出纸色、首行、作者、时间、回复数和固定标记。按作者、正文及可见回复搜索，搜索不改变墙上位置。点目录项收起抽屉，按 Cell ID 滚到原位并临时置前，完全被遮住的便签也能找到。切页或卸载清理注册，保留通用画布对象入口。
- [ ] **P1 验收。** 空白工作区建两面墙，验证独立发帖、共享讨论、权限和跨端同步。390 × 844 初始 12 张，拖走左上角 A，另外 11 张坐标不变。刷新后 A 仍固定，左上角为空。第二人发 B 补该空位，A 不动。再恢复 A，B 保持原位。回归 320 × 568、横屏 844 × 390 和桌面宽屏。纯浏览、搜索、定位、换材质及取消拖动均不改变共享 `head_seq`。

## P2 · 接入现有 Team Trip Notes 画布

- [ ] **保留页面身份。** 修改 [make.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 中现有的 `page-tips`，保留 `page-tips-content`、权限、`context_actions` 和跨页链接。建议保留外层 `flow`，在其下增加原生控件 `notes-wall` 并设为默认发帖目标。墙的手机布局取 `viewport.fill = "primary"`，画布的 `config.extend_to_edges` 指向墙，桌面把墙放在 Notes 首位。现有 `control()` 固定写入 `layout.mode = "data"`，生成墙时应按布局控件构造。只在墙生效时收起 `theme.creators` 产生的重复入口。
- [ ] **单独保留团队偏好。** `tips-1` 是表 `tips` 的卡片视图。向导 `/notes` 写入的 `who/kind/text` 仍供 `itinerary-wish` 与 `places-wish` 读取。在画布对象入口保留「团队偏好」的查看和编辑，手机能从全屏墙到达并返回。偏好记录不自动转帖，发帖也不改偏好表。
- [ ] **打通既有入口。** [QuickActions](../src/frame/desktop/src/app/aiworkspace/ui/canvas/QuickActions.tsx) 的 `action: "note"` 仍以 `ref(NOTES)` 指向画布，目标校验要求 surface。Overview、[每日页](../src/tools/buckyos-agent/aiws-packages/team-trip/src/pages.js) 和墙内发帖统一落到主墙。选中行程时保留 `plan` 的 `table_record` 关联，验证已有 Day 页即时镜像和后建 Day 页的 `linkedNotes()`，都引用同一注释。回归[通知选帖](../src/tools/buckyos-agent/aiws-packages/team-trip/src/organize.js)和[通知跳转](../src/tools/buckyos-agent/aiws-packages/team-trip/src/bar.js)。通用控件不包含旅行表名、页面 ID 或示例数据。
- [ ] **旧行程在副本上预演。** 安装新版包不自动重排已有实例。[通用模板迁移](../src/frame/aiworkspace/store/src/template/migration.rs) 的 `surfaces/defaults` 只能给已有对象补配置。新增墙和搬移便签需要结构操作，在 [upgrade.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts) 的各提前返回分支前统一规划。只处理识别出的标准 Notes 页，按原顺序将直接放置的旧 `note` Cell 移入墙并分槽，保留 Cell ID、源 ID、回复、记录锚点、每日镜像和 ACL。仅存于文件夹的批注不自动上墙。遇到同名冲突、改源、移位或自定义布局时列出跳过原因，避免写入悬空的默认墙引用。
- [ ] **验证升级可重复。** 预览列出新增墙、迁入的 Cell、保留对象和警告。沿用 `doc.prepare` 与 `--apply` 摘要确认，复核 `epoch/head_seq/acl_rev`，变化时重新预览。二次执行无变更。分别核对新建实例、0.1.24 原版和自定义副本，保留旧版本升级测试。旧宿主缺少该控件时给出升级提示并保留原数据访问路径。

## 验证与交付

- [ ] **通用控件。** 在 `src/frame/aiworkspace/controls/` 新增布局测试，运行 `deno run -A tools/build_catalog.ts`，核对生成的 [controls.json](../src/frame/aiworkspace/aiws/controls.json)，运行 `deno test --allow-read`。在 `src/` 运行 `cargo test -p aiworkspace-core -p aiworkspace-store`，补齐无效子块、抢槽、撤销、访客和撤权用例。涉及已发布落盘格式时按仓库要求同步版本、reader 与转换测试。
- [ ] **Desktop。** 在 `src/frame/desktop/` 运行 `pnpm check`，新增 `sticky-note-wall.spec.ts`，与 `sticky-note.spec.ts`、`annotations.spec.ts`、`mobile.spec.ts`、`floating-block.spec.ts`、`flow-controls.spec.ts`、`quick-form.spec.ts` 和 `directory-photos.spec.ts` 一起用 `pnpm exec playwright test -c playwright.aiworkspace.config.ts` 验证。检查触摸滚动和长按，保留原型尺寸对照图。
- [ ] **模板包。** 在模板目录运行 `deno run -A make.ts`，核对生成物和 `app.json` 版本递增，运行 `deno test --allow-read planning_test.ts bookings_test.ts upgrade_test.ts`。在 `src/` 运行 `AIWS_PACKAGE_TEST=1 uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'` 和 `uv run python frame/desktop/tests/aiworkspace/pack-trip.py <输出目录> --version <新版本>`，用 `buckyos pikg info` 核对新包。
- [ ] **真实模板回归。** 更新 [team-trip.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts) 对 Notes 的 `aiws-flow-creator` 和 `aiws-flow-host` 断言，保留 Day 页流式断言。设置 `AIWS_E2E_PIKG`、`AIWS_E2E_PACKAGE_VERSION` 和旧实例副本 `AIWS_E2E_PREVIOUS_OVERVIEW`，跑该文件、[team-trip-upgrade.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip-upgrade.spec.ts) 及 `trip-bar.spec.ts`。附新包版本、迁移预览、两人协作结果和未测项。
- [ ] **分层与文档。** 在仓库根目录运行 `uv run python .github/scripts/check-aiws-layering.py`。更新 [AIWS README](../src/frame/desktop/src/app/aiworkspace/README.md) 和[模板控件参考](../src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/references/controls.md)。按实际接口变更同步服务、共享类型、Web SDK、CLI、Agent 手册和受影响的中文文档。

## 原型对照

以下为第二版原型在 Chromium 模拟手机上的截图，尺寸 390 × 844。点开[单帖讨论](aiws-team-trip-evidence/notes-prototype/discussion.png)可查看正文、回复和固定入口。离线原型位于仓库同级的 `../.design-previews/trip-notes-prototype/trip-notes.html`。

| 两列便签墙 | 左上角便签目录 | 右下角「＋」发帖 |
| --- | --- | --- |
| ![便签墙左下角留空](aiws-team-trip-evidence/notes-prototype/wall.png) | ![搜索并定位便签](aiws-team-trip-evidence/notes-prototype/outline.png) | ![输入正文、选色和配图](aiws-team-trip-evidence/notes-prototype/compose.png) |

| 长按拖动 A | 松手后首格留空 | 新帖 B 补入首格 |
| --- | --- | --- |
| ![拖动时显示原位](aiws-team-trip-evidence/notes-prototype/hold.png) | ![固定在落点并可撤销](aiws-team-trip-evidence/notes-prototype/fixed.png) | ![新帖补空位，其他便签不动](aiws-team-trip-evidence/notes-prototype/filled.png) |
